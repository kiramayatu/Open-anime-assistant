"""Atomic JSON store and schedule matcher for Scheduled Daily Routines."""

from __future__ import annotations

from datetime import datetime, timezone
import json
import os
from pathlib import Path
import re
import tempfile
import threading
import uuid
from typing import Literal, Optional

from pydantic import BaseModel, ConfigDict, Field, field_validator, model_validator

MAX_ROUTINES = 30
_ID_RE = re.compile(r"^[A-Za-z0-9_-]{1,64}$")
_HHMM_RE = re.compile(r"^([01]\d|2[0-3]):([0-5]\d)$")
_CRON_FIELD_RE = re.compile(r"^[0-9*,/\-]+$")


def _now_iso() -> str:
    return datetime.now(timezone.utc).isoformat(timespec="seconds")


def _match_cron_field(expr: str, value: int, min_v: int, max_v: int) -> bool:
    expr = expr.strip()
    if not expr or not _CRON_FIELD_RE.fullmatch(expr):
        return False
    for part in expr.split(","):
        part = part.strip()
        if not part:
            continue
        step = 1
        if "/" in part:
            base, step_s = part.split("/", 1)
            if not step_s.isdigit() or int(step_s) <= 0:
                return False
            step = int(step_s)
        else:
            base = part
        if base == "*":
            lo, hi = min_v, max_v
        elif "-" in base:
            a, b = base.split("-", 1)
            if not (a.isdigit() and b.isdigit()):
                return False
            lo, hi = int(a), int(b)
        elif base.isdigit():
            lo = hi = int(base)
        else:
            return False
        if lo < min_v or hi > max_v or lo > hi:
            return False
        if lo <= value <= hi and (value - lo) % step == 0:
            return True
    return False


def matches_cron(cron_expr: str, dt: datetime) -> bool:
    """Match a standard 5-field cron expression: minute hour dom month dow (0=Sun..6=Sat or 7=Sun)."""
    fields = str(cron_expr or "").strip().split()
    if len(fields) != 5:
        return False
    minute, hour, dom, month, dow = fields
    # Python weekday(): Mon=0..Sun=6 -> cron dow: Sun=0, Mon=1..Sat=6
    cron_dow = (dt.weekday() + 1) % 7
    dow_norm = dow.replace("7", "0")
    return (
        _match_cron_field(minute, dt.minute, 0, 59)
        and _match_cron_field(hour, dt.hour, 0, 23)
        and _match_cron_field(dom, dt.day, 1, 31)
        and _match_cron_field(month, dt.month, 1, 12)
        and _match_cron_field(dow_norm, cron_dow, 0, 6)
    )


class Routine(BaseModel):
    model_config = ConfigDict(extra="forbid")

    id: str = Field(..., min_length=1, max_length=64)
    name: str = Field(..., min_length=1, max_length=60)
    enabled: bool = False
    schedule_type: Literal["daily", "weekdays", "weekends", "cron"] = "daily"
    time_hhmm: str = "08:00"
    cron_expr: str = ""
    prompt: str = Field(..., min_length=1, max_length=800)
    include_memories: bool = True
    speak_aloud: bool = True
    last_run_at: str = ""
    last_run_minute_key: str = ""
    last_output: str = Field(default="", max_length=2000)

    @field_validator("id")
    @classmethod
    def _id(cls, v: str) -> str:
        if not _ID_RE.match(str(v or "")):
            raise ValueError("Invalid routine id.")
        return v

    @field_validator("name")
    @classmethod
    def _name(cls, v: str) -> str:
        v = str(v or "").strip()
        if not v or any(ord(c) < 32 for c in v) or "<" in v or ">" in v:
            raise ValueError("Routine name contains disallowed characters.")
        return v

    @field_validator("time_hhmm")
    @classmethod
    def _time(cls, v: str) -> str:
        v = str(v or "08:00").strip()
        if not _HHMM_RE.fullmatch(v):
            raise ValueError("time_hhmm must be HH:MM (00:00–23:59).")
        return v

    @model_validator(mode="after")
    def _check_cron(self) -> "Routine":
        if self.schedule_type == "cron":
            parts = self.cron_expr.strip().split()
            if len(parts) != 5 or not all(_CRON_FIELD_RE.fullmatch(p) for p in parts):
                raise ValueError("cron_expr must be a valid 5-field cron expression.")
        return self


class RoutineCreate(BaseModel):
    model_config = ConfigDict(extra="forbid")

    name: str = Field(..., min_length=1, max_length=60)
    enabled: bool = True
    schedule_type: Literal["daily", "weekdays", "weekends", "cron"] = "daily"
    time_hhmm: str = "08:00"
    cron_expr: str = ""
    prompt: str = Field(..., min_length=1, max_length=800)
    include_memories: bool = True
    speak_aloud: bool = True


class RoutineUpdate(BaseModel):
    model_config = ConfigDict(extra="forbid")

    name: Optional[str] = Field(default=None, min_length=1, max_length=60)
    enabled: Optional[bool] = None
    schedule_type: Optional[Literal["daily", "weekdays", "weekends", "cron"]] = None
    time_hhmm: Optional[str] = None
    cron_expr: Optional[str] = None
    prompt: Optional[str] = Field(default=None, min_length=1, max_length=800)
    include_memories: Optional[bool] = None
    speak_aloud: Optional[bool] = None


def is_routine_due(routine: Routine, now: datetime) -> bool:
    """Return True if ``routine`` is enabled, matches ``now``, and hasn't fired this minute."""
    if not routine.enabled:
        return False
    minute_key = now.strftime("%Y-%m-%d %H:%M")
    if routine.last_run_minute_key == minute_key:
        return False
    if routine.schedule_type == "cron":
        return matches_cron(routine.cron_expr, now)
    hhmm = now.strftime("%H:%M")
    if hhmm != routine.time_hhmm:
        return False
    wd = now.weekday()  # Mon=0 .. Sun=6
    if routine.schedule_type == "weekdays":
        return wd < 5
    if routine.schedule_type == "weekends":
        return wd >= 5
    return True


def _default_routines() -> list[Routine]:
    return [
        Routine(
            id="routine_morning_briefing",
            name="Morning Briefing",
            enabled=False,
            schedule_type="weekdays",
            time_hhmm="08:00",
            prompt=(
                "Give a warm, energetic 3-sentence morning briefing. Mention any relevant ongoing "
                "projects or reminders from memory and wish the user a productive day."
            ),
            include_memories=True,
            speak_aloud=True,
        ),
        Routine(
            id="routine_evening_recap",
            name="Evening Recap",
            enabled=False,
            schedule_type="daily",
            time_hhmm="22:00",
            prompt=(
                "Give a calm, cozy 3-sentence evening wrap-up. Briefly remind the user to unwind, "
                "check tomorrow's plans, and get good rest."
            ),
            include_memories=True,
            speak_aloud=True,
        ),
    ]


class RoutineStore:
    """Thread-safe atomic JSON persistence for scheduled routines."""

    _lock = threading.RLock()

    def __init__(self, path: str | Path | None = None) -> None:
        env = os.environ.get("OLV_ROUTINES_PATH", "").strip()
        self.path = Path(path) if path else Path(env or ".routines.json")

    def _read_raw(self) -> list[Routine]:
        if not self.path.is_file() or self.path.is_symlink():
            return _default_routines()
        try:
            raw = json.loads(self.path.read_text(encoding="utf-8"))
        except Exception:
            return _default_routines()
        if not isinstance(raw, list):
            return _default_routines()
        out: list[Routine] = []
        for item in raw:
            try:
                out.append(Routine.model_validate(item))
            except Exception:
                continue
        return out

    def _write_raw(self, items: list[Routine]) -> None:
        self.path.parent.mkdir(parents=True, exist_ok=True)
        fd, tmp = tempfile.mkstemp(prefix=".routines_", dir=str(self.path.parent))
        try:
            with os.fdopen(fd, "w", encoding="utf-8") as fh:
                json.dump([r.model_dump(mode="json") for r in items], fh, ensure_ascii=False, indent=2)
            try:
                os.chmod(tmp, 0o600)
            except OSError:
                pass
            os.replace(tmp, self.path)
        finally:
            if os.path.exists(tmp):
                os.unlink(tmp)

    def list(self) -> list[Routine]:
        with self._lock:
            return self._read_raw()

    def get(self, routine_id: str) -> Optional[Routine]:
        if not _ID_RE.match(str(routine_id or "")):
            return None
        with self._lock:
            return next((r for r in self._read_raw() if r.id == routine_id), None)

    def create(self, payload: RoutineCreate) -> Routine:
        with self._lock:
            items = self._read_raw()
            if len(items) >= MAX_ROUTINES:
                raise ValueError(f"Routine limit ({MAX_ROUTINES}) reached.")
            routine = Routine(
                id="routine_" + uuid.uuid4().hex[:10],
                **payload.model_dump(),
            )
            items.append(routine)
            self._write_raw(items)
            return routine

    def update(self, routine_id: str, payload: RoutineUpdate) -> Routine:
        with self._lock:
            items = self._read_raw()
            idx = next((i for i, r in enumerate(items) if r.id == routine_id), -1)
            if idx < 0:
                raise KeyError(routine_id)
            data = items[idx].model_dump()
            for k, v in payload.model_dump(exclude_none=True).items():
                data[k] = v
            updated = Routine.model_validate(data)
            items[idx] = updated
            self._write_raw(items)
            return updated

    def record_run(self, routine_id: str, *, minute_key: str, output: str) -> Optional[Routine]:
        with self._lock:
            items = self._read_raw()
            idx = next((i for i, r in enumerate(items) if r.id == routine_id), -1)
            if idx < 0:
                return None
            items[idx].last_run_at = _now_iso()
            items[idx].last_run_minute_key = minute_key
            items[idx].last_output = str(output or "")[:2000]
            self._write_raw(items)
            return items[idx]

    def delete(self, routine_id: str) -> bool:
        with self._lock:
            items = self._read_raw()
            kept = [r for r in items if r.id != routine_id]
            if len(kept) == len(items):
                return False
            self._write_raw(kept)
            return True

