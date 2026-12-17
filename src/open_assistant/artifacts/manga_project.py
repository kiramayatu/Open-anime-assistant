"""Non-destructive Manga Translation Studio project model & storage.

A project is saved next to the translated page (``<root>/.manga_projects/<translated_id>.json``) so
bubble boxes, OCR text, translations, per-bubble typography and a glossary can be edited and the
page re-rendered without re-running OCR or the LLM.
"""

from __future__ import annotations

import io
import json
import math
import os
from pathlib import Path
import re
import tempfile
import threading
from datetime import datetime, timezone
from typing import Any, Literal, Optional, Sequence

from pydantic import BaseModel, ConfigDict, Field, field_validator, model_validator

from .manga_fonts import is_valid_font_id

MAX_BUBBLES = 80
MAX_GLOSSARY = 200
_ID_RE = re.compile(r"^[A-Za-z0-9_-]{1,64}$")
_HEX_RE = re.compile(r"^#[0-9a-fA-F]{6}$")


def _check_hex(v: str) -> str:
    v = str(v or "").strip()
    if v and not _HEX_RE.match(v):
        raise ValueError("Colors must be '#RRGGBB' or empty for automatic.")
    return v


class BubbleStyle(BaseModel):
    model_config = ConfigDict(extra="forbid")

    font_id: str = Field(default="", max_length=96)
    font_size: int = Field(default=0, ge=0, le=96)  # 0 = auto-fit
    align: Literal["center", "left", "right"] = "center"
    uppercase: bool = False
    line_spacing: float = Field(default=1.0, ge=0.7, le=2.0)
    text_color: str = ""
    bg_color: str = ""
    stroke_width: Optional[int] = Field(default=None, ge=0, le=8)
    stroke_color: str = ""
    erase_mode: Literal["auto", "ink_wipe", "solid_box", "none"] = "auto"

    @field_validator("text_color", "bg_color", "stroke_color")
    @classmethod
    def _hex(cls, v: str) -> str:
        return _check_hex(v)

    @field_validator("font_id")
    @classmethod
    def _font(cls, v: str) -> str:
        v = str(v or "").strip()
        if not is_valid_font_id(v):
            raise ValueError("Unknown font id.")
        return v


class MangaBubble(BaseModel):
    model_config = ConfigDict(extra="forbid")

    id: str = Field(..., min_length=1, max_length=24)
    bbox: list[int] = Field(..., min_length=4, max_length=4)
    ocr_text: str = Field(default="", max_length=2000)
    romanization: str = Field(default="", max_length=2000)
    translation: str = Field(default="", max_length=2000)
    confidence: float = Field(default=1.0, ge=0.0, le=1.0)
    enabled: bool = True
    verified: bool = False
    review_note: str = Field(default="", max_length=600)
    suggested_translation: str = Field(default="", max_length=2000)
    style: BubbleStyle = Field(default_factory=BubbleStyle)

    @field_validator("id")
    @classmethod
    def _id(cls, v: str) -> str:
        if not re.match(r"^[A-Za-z0-9_-]+$", v):
            raise ValueError("Invalid bubble id.")
        return v

    @field_validator("bbox", mode="before")
    @classmethod
    def _bbox(cls, v: Any) -> list[int]:
        if not isinstance(v, (list, tuple)) or len(v) != 4:
            raise ValueError("bbox must be [x1, y1, x2, y2].")
        coords: list[int] = []
        for n in v:
            if isinstance(n, bool) or not isinstance(n, (int, float)) or not math.isfinite(float(n)):
                raise ValueError("Bubble coordinates must be finite numbers.")
            if float(n) < 0 or float(n) > 100_000:
                raise ValueError("Bubble box must be a positive rectangle inside the page.")
            coords.append(int(n))
        x1, y1, x2, y2 = coords
        if x2 - x1 < 6 or y2 - y1 < 6:
            raise ValueError("Bubble box must be a positive rectangle inside the page.")
        return [x1, y1, x2, y2]


class MangaProject(BaseModel):
    model_config = ConfigDict(extra="forbid")

    version: int = 1
    project_id: str
    workspace_id: str
    source_artifact_id: str
    translated_artifact_id: str
    source_filename: str = Field(default="", max_length=255)
    translated_filename: str = Field(default="", max_length=255)
    target_language: str = Field(default="English", max_length=40)
    image_width: int = Field(default=0, ge=0)
    image_height: int = Field(default=0, ge=0)
    glossary: dict[str, str] = Field(default_factory=dict)
    bubbles: list[MangaBubble] = Field(default_factory=list)
    series_id: str = Field(default="", max_length=64)
    chapter_label: str = Field(default="", max_length=80)
    page_order: int = Field(default=0, ge=0, le=10_000)
    updated_at: str = ""

    @field_validator("series_id")
    @classmethod
    def _series(cls, v: str) -> str:
        v = str(v or "").strip()
        if v and not _ID_RE.match(v):
            raise ValueError("Invalid series id.")
        return v

    @field_validator("chapter_label")
    @classmethod
    def _chapter(cls, v: str) -> str:
        v = str(v or "").strip()
        if v and not re.fullmatch(r"[^\x00-\x1f<>]{1,80}", v):
            raise ValueError("Invalid chapter label.")
        return v

    @field_validator("project_id", "workspace_id", "source_artifact_id", "translated_artifact_id")
    @classmethod
    def _ids(cls, v: str) -> str:
        if not _ID_RE.match(str(v or "")):
            raise ValueError("Invalid identifier.")
        return v

    @field_validator("target_language")
    @classmethod
    def _lang(cls, v: str) -> str:
        v = str(v or "").strip()
        if not re.fullmatch(r"[A-Za-z0-9 _()-]{1,40}", v):
            raise ValueError("Invalid target language.")
        return v

    @field_validator("glossary")
    @classmethod
    def _glossary(cls, v: dict[str, str]) -> dict[str, str]:
        if len(v) > MAX_GLOSSARY:
            raise ValueError("Too many glossary entries.")
        out: dict[str, str] = {}
        for k, val in v.items():
            ks, vs = str(k).strip(), str(val).strip()
            if not ks or not vs or len(ks) > 80 or len(vs) > 80 or "\n" in ks + vs:
                raise ValueError("Glossary terms must be 1-80 chars on a single line.")
            out[ks] = vs
        return out

    @model_validator(mode="after")
    def _bubbles(self) -> "MangaProject":
        if len(self.bubbles) > MAX_BUBBLES:
            raise ValueError("Too many bubbles.")
        ids = [b.id for b in self.bubbles]
        if len(set(ids)) != len(ids):
            raise ValueError("Duplicate bubble ids.")
        return self


def _now() -> str:
    return datetime.now(timezone.utc).isoformat(timespec="seconds")


def _image_size(image_bytes: bytes) -> tuple[int, int]:
    try:
        from PIL import Image

        with Image.open(io.BytesIO(image_bytes)) as im:
            return int(im.size[0]), int(im.size[1])
    except Exception:
        return 0, 0


def build_project(
    *,
    workspace_id: str,
    source_artifact_id: str,
    translated_artifact_id: str,
    source_filename: str,
    translated_filename: str,
    target_language: str,
    image_bytes: bytes,
    boxes: Sequence[Any],
    translations: Sequence[str],
    glossary: Optional[dict[str, str]] = None,
    series_id: str = "",
    chapter_label: str = "",
    page_order: int = 0,
) -> MangaProject:
    """Create a project from OCR boxes (``OCRBox``-like) and their translations."""
    w, h = _image_size(image_bytes)
    bubbles: list[MangaBubble] = []
    for idx, box in enumerate(list(boxes)[:MAX_BUBBLES], 1):
        x1, y1, x2, y2 = (int(n) for n in box.bbox)
        if w:
            x1, x2 = max(0, min(x1, w - 7)), max(7, min(x2, w))
        if h:
            y1, y2 = max(0, min(y1, h - 7)), max(7, min(y2, h))
        if x2 - x1 < 6 or y2 - y1 < 6:
            continue
        raw_tr = translations[idx - 1] if idx - 1 < len(translations) else ""
        tr = re.sub(r"^[＞>≫]+\s*", "", str(raw_tr or "")).strip() or str(box.text or "")
        bubbles.append(
            MangaBubble(
                id=f"b{idx}",
                bbox=[x1, y1, x2, y2],
                ocr_text=str(box.text or "")[:2000],
                translation=tr[:2000],
                confidence=max(0.0, min(1.0, float(getattr(box, "confidence", 1.0) or 0.0))),
            )
        )
    return MangaProject(
        project_id=translated_artifact_id,
        workspace_id=workspace_id,
        source_artifact_id=source_artifact_id,
        translated_artifact_id=translated_artifact_id,
        source_filename=str(source_filename)[:255],
        translated_filename=str(translated_filename)[:255],
        target_language=target_language,
        image_width=w,
        image_height=h,
        glossary=glossary or {},
        bubbles=bubbles,
        series_id=series_id,
        chapter_label=chapter_label,
        page_order=page_order,
        updated_at=_now(),
    )


def project_render_inputs(project: MangaProject) -> tuple[list[Any], list[str], list[dict]]:
    """Return (boxes, translations, style-dicts) for enabled bubbles only."""
    from ..agent.document_ocr import OCRBox

    boxes: list[Any] = []
    translations: list[str] = []
    configs: list[dict] = []
    for b in project.bubbles:
        if not b.enabled:
            continue
        boxes.append(OCRBox(bbox=tuple(b.bbox), text=b.ocr_text, confidence=b.confidence))  # type: ignore[arg-type]
        translations.append(b.translation)
        configs.append(b.style.model_dump())
    return boxes, translations, configs


def parse_transcript_pairs(transcript_md: str) -> list[tuple[str, str]]:
    """Parse ``N. **translation**\\n   _Original:_ text`` transcript items (legacy pages)."""
    pairs: list[tuple[str, str]] = []
    for m in re.finditer(
        r"^\s*\d+\.\s+\*\*(.*?)\*\*\s*\n\s*_Original:_\s*(.*?)\s*$",
        transcript_md or "",
        re.MULTILINE,
    ):
        pairs.append((m.group(1).strip(), m.group(2).strip()))
    return pairs


class MangaProjectStore:
    """Atomic JSON store for manga translation projects."""

    _lock = threading.RLock()

    def __init__(self, root_dir: str | Path = "generated_files") -> None:
        self.dir = Path(root_dir).expanduser().resolve() / ".manga_projects"

    def _path(self, project_id: str) -> Path:
        if not _ID_RE.match(str(project_id or "")):
            raise ValueError("Invalid project id.")
        return self.dir / f"{project_id}.json"

    def save(self, project: MangaProject) -> MangaProject:
        project.updated_at = _now()
        with self._lock:
            self.dir.mkdir(parents=True, exist_ok=True)
            # A re-translation replaces the page artifact: drop superseded projects for the same page.
            for other in self.list():
                if (
                    other.project_id != project.project_id
                    and other.workspace_id == project.workspace_id
                    and other.translated_filename == project.translated_filename
                ):
                    self.delete(other.project_id)
            fd, tmp = tempfile.mkstemp(prefix=".proj_", dir=str(self.dir))
            try:
                with os.fdopen(fd, "w", encoding="utf-8") as fh:
                    json.dump(project.model_dump(mode="json"), fh, ensure_ascii=False)
                try:
                    os.chmod(tmp, 0o600)
                except OSError:
                    pass
                os.replace(tmp, self._path(project.project_id))
            finally:
                if os.path.exists(tmp):
                    os.unlink(tmp)
        return project

    def load(self, project_id: str) -> Optional[MangaProject]:
        try:
            path = self._path(project_id)
        except ValueError:
            return None
        with self._lock:
            if not path.is_file() or path.is_symlink():
                return None
            try:
                return MangaProject.model_validate_json(path.read_text(encoding="utf-8"))
            except Exception:
                return None

    def delete(self, project_id: str) -> bool:
        try:
            path = self._path(project_id)
        except ValueError:
            return False
        with self._lock:
            if path.is_file() and not path.is_symlink():
                path.unlink()
                return True
        return False

    def list(self) -> list[MangaProject]:
        out: list[MangaProject] = []
        with self._lock:
            if not self.dir.is_dir():
                return out
            for p in sorted(self.dir.glob("*.json")):
                if p.is_symlink() or p.name in ("series.json", "style_presets.json"):
                    continue
                try:
                    out.append(MangaProject.model_validate_json(p.read_text(encoding="utf-8")))
                except Exception:
                    continue
        out.sort(key=lambda pr: pr.updated_at, reverse=True)
        return out

    def find(self, artifact_id: str) -> Optional[MangaProject]:
        """Find a project by its translated artifact id or its source artifact id."""
        direct = self.load(artifact_id)
        if direct is not None:
            return direct
        for pr in self.list():
            if pr.source_artifact_id == artifact_id:
                return pr
        return None

