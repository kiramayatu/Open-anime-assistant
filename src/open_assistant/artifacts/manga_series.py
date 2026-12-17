"""Manga Studio Chapter Mode: shared Series Glossaries and reusable typography Style Presets.

Both are stored as small atomic JSON files next to page projects
(``<root>/.manga_projects/series.json`` and ``style_presets.json``, mode ``0o600``).
"""

from __future__ import annotations

import json
import os
from pathlib import Path
import re
import tempfile
import threading
import uuid
from datetime import datetime, timezone
from typing import Optional

from pydantic import BaseModel, ConfigDict, Field, field_validator

from .manga_project import BubbleStyle

MAX_SERIES = 50
MAX_SERIES_GLOSSARY = 300
MAX_STYLE_PRESETS = 30
_ID_RE = re.compile(r"^[A-Za-z0-9_-]{1,64}$")
_NAME_RE = re.compile(r"^[^\x00-\x1f<>]{1,60}$")
_LANG_RE = re.compile(r"^[A-Za-z0-9 _()-]{1,40}$")


def _now() -> str:
    return datetime.now(timezone.utc).isoformat(timespec="seconds")


def _clean_name(v: str) -> str:
    v = str(v or "").strip()
    if not _NAME_RE.fullmatch(v):
        raise ValueError("Name must be 1-60 characters without control characters or angle brackets.")
    return v


def validate_glossary(v: dict, limit: int) -> dict[str, str]:
    if not isinstance(v, dict):
        raise ValueError("Glossary must be an object.")
    if len(v) > limit:
        raise ValueError(f"Too many glossary entries (max {limit}).")
    out: dict[str, str] = {}
    for k, val in v.items():
        ks, vs = str(k).strip(), str(val).strip()
        if not ks or not vs or len(ks) > 80 or len(vs) > 80 or "\n" in ks + vs or "\r" in ks + vs:
            raise ValueError("Glossary terms must be 1-80 chars on a single line.")
        out[ks] = vs
    return out


class SeriesGlossary(BaseModel):
    model_config = ConfigDict(extra="forbid")

    series_id: str
    name: str
    glossary: dict[str, str] = Field(default_factory=dict)
    default_target_language: str = "English"
    updated_at: str = ""

    @field_validator("series_id")
    @classmethod
    def _sid(cls, v: str) -> str:
        if not _ID_RE.match(str(v or "")):
            raise ValueError("Invalid series id.")
        return v

    @field_validator("name")
    @classmethod
    def _name(cls, v: str) -> str:
        return _clean_name(v)

    @field_validator("glossary")
    @classmethod
    def _gloss(cls, v: dict) -> dict[str, str]:
        return validate_glossary(v, MAX_SERIES_GLOSSARY)

    @field_validator("default_target_language")
    @classmethod
    def _lang(cls, v: str) -> str:
        v = str(v or "English").strip()
        if not _LANG_RE.fullmatch(v):
            raise ValueError("Invalid target language.")
        return v


class StylePreset(BaseModel):
    model_config = ConfigDict(extra="forbid")

    preset_id: str
    name: str
    builtin: bool = False
    style: BubbleStyle = Field(default_factory=BubbleStyle)

    @field_validator("preset_id")
    @classmethod
    def _pid(cls, v: str) -> str:
        if not _ID_RE.match(str(v or "")):
            raise ValueError("Invalid preset id.")
        return v

    @field_validator("name")
    @classmethod
    def _name(cls, v: str) -> str:
        return _clean_name(v)


BUILTIN_PRESETS: tuple[StylePreset, ...] = (
    StylePreset(
        preset_id="builtin_dialogue",
        name="Dialogue (Bold)",
        builtin=True,
        style=BubbleStyle(font_id="sans_bold", align="center", erase_mode="auto"),
    ),
    StylePreset(
        preset_id="builtin_narration",
        name="Narration (Serif Box)",
        builtin=True,
        style=BubbleStyle(font_id="serif", align="left", erase_mode="solid_box", line_spacing=1.1),
    ),
    StylePreset(
        preset_id="builtin_sfx",
        name="SFX (Outlined)",
        builtin=True,
        style=BubbleStyle(
            font_id="comic",
            uppercase=True,
            text_color="#111111",
            stroke_width=3,
            stroke_color="#ffffff",
            erase_mode="ink_wipe",
        ),
    ),
    StylePreset(
        preset_id="builtin_whisper",
        name="Whisper (Small)",
        builtin=True,
        style=BubbleStyle(font_id="sans_bold", font_size=12, text_color="#475569", line_spacing=1.05),
    ),
)
_BUILTIN_IDS = {p.preset_id for p in BUILTIN_PRESETS}


class _AtomicJsonFile:
    _lock = threading.RLock()

    def __init__(self, path: Path) -> None:
        self.path = path

    def read(self) -> list:
        with self._lock:
            if not self.path.is_file() or self.path.is_symlink():
                return []
            try:
                data = json.loads(self.path.read_text(encoding="utf-8"))
            except Exception:
                return []
            return data if isinstance(data, list) else []

    def write(self, items: list) -> None:
        with self._lock:
            self.path.parent.mkdir(parents=True, exist_ok=True)
            fd, tmp = tempfile.mkstemp(prefix=".tmp_", dir=str(self.path.parent))
            try:
                with os.fdopen(fd, "w", encoding="utf-8") as fh:
                    json.dump(items, fh, ensure_ascii=False)
                try:
                    os.chmod(tmp, 0o600)
                except OSError:
                    pass
                os.replace(tmp, self.path)
            finally:
                if os.path.exists(tmp):
                    os.unlink(tmp)


class SeriesStore:
    def __init__(self, root_dir: str | Path = "generated_files") -> None:
        self._file = _AtomicJsonFile(Path(root_dir).expanduser().resolve() / ".manga_projects" / "series.json")

    def list(self) -> list[SeriesGlossary]:
        out: list[SeriesGlossary] = []
        for raw in self._file.read():
            try:
                out.append(SeriesGlossary.model_validate(raw))
            except Exception:
                continue
        out.sort(key=lambda s: s.name.lower())
        return out

    def get(self, series_id: str) -> Optional[SeriesGlossary]:
        if not _ID_RE.match(str(series_id or "")):
            return None
        return next((s for s in self.list() if s.series_id == series_id), None)

    def create(self, name: str, glossary: Optional[dict] = None, default_target_language: str = "English") -> SeriesGlossary:
        with _AtomicJsonFile._lock:
            items = self.list()
            if len(items) >= MAX_SERIES:
                raise ValueError(f"Series limit ({MAX_SERIES}) reached.")
            clean = _clean_name(name)
            if any(s.name.lower() == clean.lower() for s in items):
                raise ValueError("A series with this name already exists.")
            series = SeriesGlossary(
                series_id="series_" + uuid.uuid4().hex[:12],
                name=clean,
                glossary=glossary or {},
                default_target_language=default_target_language or "English",
                updated_at=_now(),
            )
            items.append(series)
            self._file.write([s.model_dump(mode="json") for s in items])
            return series

    def update(self, series_id: str, *, name: Optional[str] = None, glossary: Optional[dict] = None,
               default_target_language: Optional[str] = None) -> SeriesGlossary:
        with _AtomicJsonFile._lock:
            items = self.list()
            idx = next((i for i, s in enumerate(items) if s.series_id == series_id), -1)
            if idx < 0:
                raise KeyError(series_id)
            data = items[idx].model_dump()
            if name is not None:
                clean = _clean_name(name)
                if any(s.name.lower() == clean.lower() and s.series_id != series_id for s in items):
                    raise ValueError("A series with this name already exists.")
                data["name"] = clean
            if glossary is not None:
                data["glossary"] = glossary
            if default_target_language is not None:
                data["default_target_language"] = default_target_language
            data["updated_at"] = _now()
            items[idx] = SeriesGlossary.model_validate(data)
            self._file.write([s.model_dump(mode="json") for s in items])
            return items[idx]

    def delete(self, series_id: str) -> bool:
        with _AtomicJsonFile._lock:
            items = self.list()
            kept = [s for s in items if s.series_id != series_id]
            if len(kept) == len(items):
                return False
            self._file.write([s.model_dump(mode="json") for s in kept])
            return True


class StylePresetStore:
    def __init__(self, root_dir: str | Path = "generated_files") -> None:
        self._file = _AtomicJsonFile(
            Path(root_dir).expanduser().resolve() / ".manga_projects" / "style_presets.json"
        )

    def _custom(self) -> list[StylePreset]:
        out: list[StylePreset] = []
        for raw in self._file.read():
            try:
                p = StylePreset.model_validate(raw)
            except Exception:
                continue
            if p.preset_id not in _BUILTIN_IDS:
                p.builtin = False
                out.append(p)
        return out

    def list(self) -> list[StylePreset]:
        return [p.model_copy(deep=True) for p in BUILTIN_PRESETS] + self._custom()

    def get(self, preset_id: str) -> Optional[StylePreset]:
        return next((p for p in self.list() if p.preset_id == preset_id), None)

    def create(self, name: str, style: dict | BubbleStyle) -> StylePreset:
        with _AtomicJsonFile._lock:
            custom = self._custom()
            if len(custom) >= MAX_STYLE_PRESETS:
                raise ValueError(f"Style preset limit ({MAX_STYLE_PRESETS}) reached.")
            preset = StylePreset(
                preset_id="preset_" + uuid.uuid4().hex[:12],
                name=name,
                builtin=False,
                style=style if isinstance(style, BubbleStyle) else BubbleStyle.model_validate(style),
            )
            custom.append(preset)
            self._file.write([p.model_dump(mode="json") for p in custom])
            return preset

    def delete(self, preset_id: str) -> bool:
        if preset_id in _BUILTIN_IDS:
            raise ValueError("Built-in presets cannot be deleted.")
        with _AtomicJsonFile._lock:
            custom = self._custom()
            kept = [p for p in custom if p.preset_id != preset_id]
            if len(kept) == len(custom):
                return False
            self._file.write([p.model_dump(mode="json") for p in kept])
            return True


def merged_glossary(series: Optional[SeriesGlossary], page_glossary: dict[str, str]) -> dict[str, str]:
    """Series terms first, page-level terms override (page wins on conflicts)."""
    out: dict[str, str] = dict(series.glossary) if series else {}
    out.update(page_glossary or {})
    return out

