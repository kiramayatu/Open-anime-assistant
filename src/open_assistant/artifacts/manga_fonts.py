"""Font registry for the Manga Translation Studio (built-in presets + safe custom uploads)."""

from __future__ import annotations

import os
from pathlib import Path
import re
import tempfile
from typing import Optional

MAX_FONT_BYTES = 15 * 1024 * 1024
MAX_CUSTOM_FONTS = 50
ALLOWED_FONT_EXTENSIONS = {".ttf", ".otf", ".ttc"}
_FONT_MAGIC = (b"\x00\x01\x00\x00", b"OTTO", b"true", b"ttcf")
_SAFE_NAME_RE = re.compile(r"[^A-Za-z0-9._-]+")
_CUSTOM_PREFIX = "custom:"

DEFAULT_FONT_DIR = Path("data/manga_fonts")

# Preset id -> (label, candidate font files across Linux & Windows)
FONT_PRESETS: dict[str, tuple[str, tuple[str, ...]]] = {
    "sans_bold": (
        "Bold Manga Dialogue (Sans Bold)",
        (
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc",
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Bold.ttc",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
            "C:/Windows/Fonts/arialbd.ttf",
            "C:/Windows/Fonts/segoeuib.ttf",
        ),
    ),
    "comic": (
        "Comic / Hand-Lettered",
        (
            "/usr/share/fonts/truetype/comic-neue/ComicNeue-Bold.otf",
            "/usr/share/fonts/truetype/comic/comic.ttf",
            "C:/Windows/Fonts/comicbd.ttf",
            "C:/Windows/Fonts/comic.ttf",
        ),
    ),
    "serif": (
        "Serif Narration Box",
        (
            "/usr/share/fonts/opentype/noto/NotoSerifCJK-Bold.ttc",
            "/usr/share/fonts/truetype/dejavu/DejaVuSerif-Bold.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSerif-Bold.ttf",
            "C:/Windows/Fonts/timesbd.ttf",
            "C:/Windows/Fonts/georgiab.ttf",
        ),
    ),
    "mono": (
        "Monospace / System UI",
        (
            "/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationMono-Bold.ttf",
            "C:/Windows/Fonts/consolab.ttf",
            "C:/Windows/Fonts/consola.ttf",
        ),
    ),
    "cjk_gothic": (
        "CJK Gothic (JP/KR/ZH friendly)",
        (
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
            "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc",
            "C:/Windows/Fonts/msgothic.ttc",
            "C:/Windows/Fonts/YuGothB.ttc",
        ),
    ),
}


def _font_dir() -> Path:
    env = os.environ.get("OLV_MANGA_FONT_DIR", "").strip()
    return Path(env) if env else DEFAULT_FONT_DIR


def _preset_path(preset_id: str) -> Optional[str]:
    entry = FONT_PRESETS.get(preset_id)
    if not entry:
        return None
    for cand in entry[1]:
        if Path(cand).is_file():
            return cand
    return None


def sanitize_font_filename(raw: str) -> str:
    base = str(raw or "").replace("\\", "/").rsplit("/", 1)[-1].strip().lstrip(".")
    ext = Path(base).suffix.lower()
    if ext not in ALLOWED_FONT_EXTENSIONS:
        raise ValueError("Font must be a .ttf, .otf, or .ttc file.")
    stem = _SAFE_NAME_RE.sub("_", Path(base).stem).strip("._")[:60] or "font"
    return f"{stem}{ext}"


def resolve_font_path(font_id: str) -> Optional[str]:
    """Return a safe on-disk font path for a preset or ``custom:<file>`` id (or None)."""
    fid = str(font_id or "").strip()
    if not fid:
        return None
    if fid.startswith(_CUSTOM_PREFIX):
        try:
            name = sanitize_font_filename(fid[len(_CUSTOM_PREFIX):])
        except ValueError:
            return None
        root = _font_dir().resolve()
        path = (root / name).resolve()
        if path.parent == root and path.is_file() and not path.is_symlink():
            return str(path)
        return None
    return _preset_path(fid)


def is_valid_font_id(font_id: str) -> bool:
    fid = str(font_id or "").strip()
    if not fid:
        return True
    if fid.startswith(_CUSTOM_PREFIX):
        try:
            sanitize_font_filename(fid[len(_CUSTOM_PREFIX):])
            return True
        except ValueError:
            return False
    return fid in FONT_PRESETS


def list_fonts() -> list[dict]:
    fonts: list[dict] = [
        {"id": pid, "label": label, "kind": "preset", "available": _preset_path(pid) is not None}
        for pid, (label, _) in FONT_PRESETS.items()
    ]
    root = _font_dir()
    if root.is_dir():
        for p in sorted(root.iterdir()):
            if p.is_file() and not p.is_symlink() and p.suffix.lower() in ALLOWED_FONT_EXTENSIONS:
                fonts.append(
                    {"id": f"{_CUSTOM_PREFIX}{p.name}", "label": f"{p.name} (custom)", "kind": "custom", "available": True}
                )
    return fonts


def save_custom_font(filename: str, data: bytes) -> dict:
    """Validate (size + magic bytes + PIL load) and store an uploaded font."""
    name = sanitize_font_filename(filename)
    if not data or len(data) > MAX_FONT_BYTES:
        raise ValueError("Font file is empty or exceeds the 15 MB limit.")
    if not data[:4] in _FONT_MAGIC:
        raise ValueError("File is not a valid TrueType/OpenType font.")
    root = _font_dir()
    root.mkdir(parents=True, exist_ok=True, mode=0o700)
    try:
        os.chmod(root, 0o700)
    except OSError:
        pass
    root_resolved = root.resolve()
    dest = (root_resolved / name).resolve()
    if dest.parent != root_resolved or dest.is_symlink():
        raise ValueError("Invalid font destination.")
    if not dest.exists():
        existing_custom = [
            p for p in root_resolved.iterdir()
            if p.is_file() and not p.is_symlink() and p.suffix.lower() in ALLOWED_FONT_EXTENSIONS
        ]
        if len(existing_custom) >= MAX_CUSTOM_FONTS:
            raise ValueError(f"Custom font limit ({MAX_CUSTOM_FONTS}) reached.")
    fd, tmp = tempfile.mkstemp(prefix=".font_", dir=str(root_resolved))
    try:
        with os.fdopen(fd, "wb") as fh:
            fh.write(data)
        try:
            from PIL import ImageFont

            ImageFont.truetype(tmp, size=14)
        except Exception as exc:
            raise ValueError("Font could not be loaded (corrupt or unsupported).") from exc
        os.replace(tmp, dest)
    finally:
        if os.path.exists(tmp):
            os.unlink(tmp)
    try:
        os.chmod(dest, 0o600)
    except OSError:
        pass
    return {"id": f"{_CUSTOM_PREFIX}{name}", "label": f"{name} (custom)", "kind": "custom", "available": True}

