"""Persistent store & Pydantic schema for cross-platform Custom Voice & Action Commands."""

from __future__ import annotations

from enum import Enum
import json
import os
from pathlib import Path
import re
import tempfile
import threading
from typing import Any, List, Optional
from urllib.parse import urlparse

from pydantic import BaseModel, ConfigDict, Field, field_validator, model_validator

DEFAULT_COMMANDS_PATH = ".custom_commands.json"
_SLUG_RE = re.compile(r"[^a-z0-9_-]+")

# Security denylist: general-purpose shells, script interpreters, & LOLBins are never allowed
# in `launch_app` targets (prevents turning voice-command configs into arbitrary code execution).
BLOCKED_LAUNCH_BINARIES: frozenset[str] = frozenset(
    {
        "sh",
        "bash",
        "zsh",
        "dash",
        "fish",
        "ksh",
        "csh",
        "tcsh",
        "cmd",
        "powershell",
        "pwsh",
        "wsl",
        "python",
        "python2",
        "python3",
        "py",
        "pyw",
        "pythonw",
        "node",
        "nodejs",
        "deno",
        "bun",
        "perl",
        "ruby",
        "php",
        "lua",
        "awk",
        "gawk",
        "sed",
        "env",
        "xargs",
        "sudo",
        "su",
        "pkexec",
        "doas",
        "nohup",
        "timeout",
        "mshta",
        "rundll32",
        "regsvr32",
        "wscript",
        "cscript",
        "reg",
        "certutil",
        "bitsadmin",
        "msiexec",
        "schtasks",
        "sc",
        "net",
        "netsh",
        "curl",
        "wget",
        "nc",
        "ncat",
        "netcat",
        "socat",
        "ssh",
        "scp",
        "sftp",
        "docker",
        "podman",
        "kubectl",
    }
)

BLOCKED_LAUNCH_EXTENSIONS: frozenset[str] = frozenset(
    {
        ".bat",
        ".cmd",
        ".ps1",
        ".vbs",
        ".vbe",
        ".js",
        ".jse",
        ".wsf",
        ".wsh",
        ".hta",
        ".msi",
        ".scr",
        ".pif",
        ".com",
        ".sh",
        ".bash",
        ".zsh",
        ".py",
        ".pyw",
        ".pl",
        ".rb",
        ".php",
        ".jar",
    }
)

BLOCKED_LAUNCH_EXACT_ARGS: frozenset[str] = frozenset(
    {
        "-c",
        "/c",
        "/k",
        "-e",
        "--eval",
        "-command",
        "/command",
        "-encodedcommand",
        "-enc",
        "--inspect",
        "--inspect-brk",
    }
)

BLOCKED_LAUNCH_ARG_PREFIXES: tuple[str, ...] = (
    "--gpu-launcher",
    "--renderer-cmd-prefix",
    "--utility-cmd-prefix",
    "--ppapi-plugin-launcher",
    "--browser-subprocess-path",
    "--no-sandbox",
    "--load-extension",
    "--disable-web-security",
    "--remote-debugging-port",
    "--inspect=",
    "--inspect-brk=",
)


def validate_safe_launch_binary_spec(raw_spec: str) -> None:
    """Reject shells, script interpreters, and batch/script extensions in launch_app targets."""
    spec = str(raw_spec or "").strip().strip('"').strip("'")
    if not spec:
        return
    norm = spec.replace("\\", "/")
    base = norm.rsplit("/", 1)[-1].strip().lower()
    if not base:
        raise ValueError("Invalid executable target.")

    dot_idx = base.rfind(".")
    ext = base[dot_idx:] if dot_idx > 0 else ""
    if ext in BLOCKED_LAUNCH_EXTENSIONS:
        raise ValueError(
            f"Script/installer extension '{ext}' is not permitted in launch_app targets."
        )

    stem = base[:dot_idx] if ext == ".exe" else base
    # Strip trailing version numbers (e.g. python3.12 -> python)
    versionless = re.sub(r"[\d._-]+$", "", stem)
    if stem in BLOCKED_LAUNCH_BINARIES or (
        versionless in {"python", "bash", "zsh", "php", "perl", "ruby", "lua", "node"}
    ):
        raise ValueError(
            f"Shell and script interpreter binaries ('{base}') are blocked in launch_app targets."
        )


def validate_safe_launch_arg(arg: str) -> None:
    """Reject inline code-execution and Chromium/Electron launcher-hijack flags."""
    low = str(arg or "").strip().lower()
    if not low:
        return
    if low in BLOCKED_LAUNCH_EXACT_ARGS:
        raise ValueError(f"Dangerous execution flag '{arg}' is blocked in command arguments.")
    for pref in BLOCKED_LAUNCH_ARG_PREFIXES:
        if low == pref or low.startswith(pref + "=") or low.startswith(pref + " "):
            raise ValueError(
                f"Dangerous launcher argument '{arg}' is blocked in command arguments."
            )


class ActionType(str, Enum):
    OPEN_URL = "open_url"
    LAUNCH_APP = "launch_app"
    MEDIA_CONTROL = "media_control"
    ASSISTANT_ACTION = "assistant_action"


class MatchMode(str, Enum):
    CONTAINS = "contains"
    PREFIX = "prefix"
    EXACT = "exact"


class CommandTarget(BaseModel):
    model_config = ConfigDict(extra="forbid")

    url: str = Field(default="", max_length=2048)
    windows: str = Field(default="", max_length=512)
    linux: str = Field(default="", max_length=512)
    args: List[str] = Field(default_factory=list, max_length=12)
    media_action: str = Field(default="", max_length=32)
    slash_command: str = Field(default="", max_length=500)

    @field_validator("url", "windows", "linux", "media_action", "slash_command")
    @classmethod
    def _clean_str(cls, v: str) -> str:
        s = str(v or "").strip()
        if "\x00" in s or "\r" in s or "\n" in s:
            raise ValueError("Control characters are not permitted in command targets.")
        return s

    @field_validator("args")
    @classmethod
    def _clean_args(cls, v: List[str]) -> List[str]:
        cleaned: List[str] = []
        for item in (v or [])[:12]:
            s = str(item or "").strip()
            if not s:
                continue
            if "\x00" in s or "\r" in s or "\n" in s:
                raise ValueError("Control characters are not permitted in command arguments.")
            if "{query}" in s.lower():
                raise ValueError("Dynamic {query} slots are forbidden in launch_app arguments.")
            if len(s) > 256:
                raise ValueError("Each command argument must be <= 256 characters.")
            validate_safe_launch_arg(s)
            cleaned.append(s)
        return cleaned


def _validate_command_logic(
    action_type: ActionType, triggers: List[str], target: CommandTarget
) -> None:
    if not triggers:
        raise ValueError("At least one trigger phrase is required.")

    has_query_trigger = any("{query}" in t.lower() for t in triggers)
    if has_query_trigger and action_type is not ActionType.OPEN_URL:
        raise ValueError("The '{query}' voice slot is only supported for 'open_url' commands.")

    if action_type is ActionType.OPEN_URL:
        if not target.url:
            raise ValueError("'target.url' is required for 'open_url' commands.")
        sample_url = re.sub(r"\{query\}", "test", target.url, flags=re.IGNORECASE)
        parsed = urlparse(sample_url)
        if (parsed.scheme or "").lower() not in ("http", "https") or not parsed.netloc:
            raise ValueError("'open_url' must use a valid http:// or https:// URL.")
        if has_query_trigger and "{query}" not in target.url.lower():
            raise ValueError(
                "When a trigger includes '{query}', target.url must also contain '{query}'."
            )
    elif action_type is ActionType.LAUNCH_APP:
        if not target.windows and not target.linux:
            raise ValueError(
                "Provide at least one executable/alias in 'target.windows' or 'target.linux'."
            )
        validate_safe_launch_binary_spec(target.windows)
        validate_safe_launch_binary_spec(target.linux)
    elif action_type is ActionType.MEDIA_CONTROL:
        if target.media_action not in {"play_pause", "next", "previous", "mute"}:
            raise ValueError(
                "'target.media_action' must be one of: play_pause, next, previous, mute."
            )
    elif action_type is ActionType.ASSISTANT_ACTION:
        if not target.slash_command:
            raise ValueError("'target.slash_command' is required for 'assistant_action'.")


def _normalize_triggers(raw_triggers: List[str]) -> List[str]:
    out: List[str] = []
    seen: set[str] = set()
    for t in (raw_triggers or [])[:20]:
        s = re.sub(r"\s+", " ", str(t or "").strip())
        if not s or len(s) < 2 or len(s) > 120:
            continue
        if "\x00" in s or "\r" in s or "\n" in s:
            continue
        low = s.lower()
        if low not in seen:
            seen.add(low)
            out.append(s)
    return out


class CustomCommand(BaseModel):
    model_config = ConfigDict(extra="forbid")

    id: str = Field(..., min_length=1, max_length=64)
    name: str = Field(..., min_length=1, max_length=80)
    enabled: bool = True
    triggers: List[str] = Field(..., min_length=1, max_length=20)
    match_mode: MatchMode = MatchMode.CONTAINS
    action_type: ActionType
    target: CommandTarget = Field(default_factory=CommandTarget)
    reply_text: str = Field(default="", max_length=240)
    allow_from_web: bool = True

    @field_validator("id")
    @classmethod
    def _clean_id(cls, v: str) -> str:
        slug = _SLUG_RE.sub("_", str(v or "").strip().lower()).strip("_")[:64]
        if not slug:
            raise ValueError("Invalid command id.")
        return slug

    @field_validator("name", "reply_text")
    @classmethod
    def _clean_text(cls, v: str) -> str:
        return re.sub(r"[\r\n\x00]+", " ", str(v or "")).strip()

    @field_validator("triggers")
    @classmethod
    def _clean_trigs(cls, v: List[str]) -> List[str]:
        norm = _normalize_triggers(v)
        if not norm:
            raise ValueError("Provide at least one valid trigger phrase (2–120 chars).")
        return norm

    @model_validator(mode="after")
    def _check_consistency(self) -> "CustomCommand":
        _validate_command_logic(self.action_type, self.triggers, self.target)
        return self


class CustomCommandCreate(BaseModel):
    model_config = ConfigDict(extra="forbid")

    id: Optional[str] = Field(default=None, max_length=64)
    name: str = Field(..., min_length=1, max_length=80)
    enabled: bool = True
    triggers: List[str] = Field(..., min_length=1, max_length=20)
    match_mode: MatchMode = MatchMode.CONTAINS
    action_type: ActionType
    target: CommandTarget = Field(default_factory=CommandTarget)
    reply_text: str = Field(default="", max_length=240)
    allow_from_web: bool = True


class CustomCommandUpdate(BaseModel):
    model_config = ConfigDict(extra="forbid")

    name: Optional[str] = Field(default=None, min_length=1, max_length=80)
    enabled: Optional[bool] = None
    triggers: Optional[List[str]] = None
    match_mode: Optional[MatchMode] = None
    action_type: Optional[ActionType] = None
    target: Optional[CommandTarget] = None
    reply_text: Optional[str] = Field(default=None, max_length=240)
    allow_from_web: Optional[bool] = None


def default_starter_commands() -> List[CustomCommand]:
    """Built-in cross-platform starter commands (editable/toggleable by user)."""
    return [
        CustomCommand(
            id="open_chrome",
            name="Google Chrome",
            enabled=True,
            triggers=["open chrome", "launch chrome", "open google chrome"],
            match_mode=MatchMode.CONTAINS,
            action_type=ActionType.LAUNCH_APP,
            target=CommandTarget(windows="chrome.exe", linux="google-chrome"),
            reply_text="Opening Google Chrome for you!",
            allow_from_web=True,
        ),
        CustomCommand(
            id="open_brave",
            name="Brave Browser",
            enabled=True,
            triggers=["open brave", "launch brave", "open brave browser"],
            match_mode=MatchMode.CONTAINS,
            action_type=ActionType.LAUNCH_APP,
            target=CommandTarget(windows="brave.exe", linux="brave-browser"),
            reply_text="Opening Brave Browser!",
            allow_from_web=True,
        ),
        CustomCommand(
            id="open_vscode",
            name="VS Code",
            enabled=True,
            triggers=["open vscode", "open vs code", "launch vscode"],
            match_mode=MatchMode.CONTAINS,
            action_type=ActionType.LAUNCH_APP,
            target=CommandTarget(windows="code.exe", linux="code"),
            reply_text="Launching VS Code!",
            allow_from_web=True,
        ),
        CustomCommand(
            id="open_youtube",
            name="YouTube",
            enabled=True,
            triggers=["open youtube", "go to youtube"],
            match_mode=MatchMode.CONTAINS,
            action_type=ActionType.OPEN_URL,
            target=CommandTarget(url="https://www.youtube.com"),
            reply_text="Opening YouTube!",
            allow_from_web=True,
        ),
        CustomCommand(
            id="search_youtube",
            name="Search YouTube",
            enabled=True,
            triggers=["search youtube for {query}", "youtube search {query}"],
            match_mode=MatchMode.PREFIX,
            action_type=ActionType.OPEN_URL,
            target=CommandTarget(url="https://www.youtube.com/results?search_query={query}"),
            reply_text="Searching YouTube for {query}!",
            allow_from_web=True,
        ),
        CustomCommand(
            id="search_google",
            name="Google Search",
            enabled=True,
            triggers=["search google for {query}", "google search {query}"],
            match_mode=MatchMode.PREFIX,
            action_type=ActionType.OPEN_URL,
            target=CommandTarget(url="https://www.google.com/search?q={query}"),
            reply_text="Searching Google for {query}!",
            allow_from_web=True,
        ),
        CustomCommand(
            id="media_play_pause",
            name="Play / Pause Media",
            enabled=True,
            triggers=["pause music", "resume music", "toggle music"],
            match_mode=MatchMode.CONTAINS,
            action_type=ActionType.MEDIA_CONTROL,
            target=CommandTarget(media_action="play_pause"),
            reply_text="Toggled media playback!",
            allow_from_web=True,
        ),
    ]


class CustomCommandStore:
    """Thread-safe owner-only JSON store for Custom Voice & Action Commands."""

    def __init__(self, path: str | Path | None = None) -> None:
        env_path = os.environ.get("OLV_CUSTOM_COMMANDS_PATH", "").strip()
        self.path = Path(path or env_path or DEFAULT_COMMANDS_PATH).resolve()
        self._lock = threading.RLock()
        self._ensure_initialized()

    def _ensure_initialized(self) -> None:
        with self._lock:
            if not self.path.exists():
                self._write_commands(default_starter_commands())

    def _write_commands(self, commands: List[CustomCommand]) -> None:
        self.path.parent.mkdir(parents=True, exist_ok=True)
        payload = {
            "version": 1,
            "commands": [c.model_dump(mode="json") for c in commands],
        }
        fd, tmp_str = tempfile.mkstemp(
            prefix=".custom_cmds_", suffix=".json", dir=str(self.path.parent)
        )
        os.close(fd)
        tmp_path = Path(tmp_str)
        try:
            tmp_path.write_text(
                json.dumps(payload, indent=2, ensure_ascii=False) + "\n",
                encoding="utf-8",
            )
            try:
                os.chmod(tmp_path, 0o600)
            except OSError:
                pass
            os.replace(tmp_path, self.path)
        except Exception:
            tmp_path.unlink(missing_ok=True)
            raise

    def list_commands(self, *, enabled_only: bool = False) -> List[CustomCommand]:
        with self._lock:
            if not self.path.is_file() or self.path.is_symlink():
                return []
            try:
                raw = json.loads(self.path.read_text(encoding="utf-8"))
            except Exception:
                return []
            items = raw.get("commands", []) if isinstance(raw, dict) else []
            out: List[CustomCommand] = []
            for entry in items:
                try:
                    cmd = CustomCommand.model_validate(entry)
                    if not enabled_only or cmd.enabled:
                        out.append(cmd)
                except Exception:
                    continue
            return out

    def get(self, command_id: str) -> Optional[CustomCommand]:
        clean_id = _SLUG_RE.sub("_", str(command_id or "").strip().lower()).strip("_")
        for c in self.list_commands():
            if c.id == clean_id:
                return c
        return None

    def create(self, payload: CustomCommandCreate) -> CustomCommand:
        with self._lock:
            existing = self.list_commands()
            existing_ids = {c.id for c in existing}
            base_slug = _SLUG_RE.sub(
                "_", str(payload.id or payload.name).strip().lower()
            ).strip("_")[:56] or "cmd"
            slug = base_slug
            idx = 2
            while slug in existing_ids:
                slug = f"{base_slug}_{idx}"
                idx += 1
            cmd = CustomCommand(
                id=slug,
                name=payload.name,
                enabled=payload.enabled,
                triggers=payload.triggers,
                match_mode=payload.match_mode,
                action_type=payload.action_type,
                target=payload.target,
                reply_text=payload.reply_text,
                allow_from_web=payload.allow_from_web,
            )
            existing.append(cmd)
            self._write_commands(existing)
            return cmd

    def update(self, command_id: str, patch: CustomCommandUpdate) -> CustomCommand:
        with self._lock:
            existing = self.list_commands()
            clean_id = _SLUG_RE.sub("_", str(command_id or "").strip().lower()).strip("_")
            for idx, cur in enumerate(existing):
                if cur.id == clean_id:
                    merged: dict[str, Any] = cur.model_dump()
                    changes = patch.model_dump(exclude_unset=True)
                    merged.update(changes)
                    updated = CustomCommand.model_validate(merged)
                    existing[idx] = updated
                    self._write_commands(existing)
                    return updated
            raise KeyError(f"Command '{command_id}' not found.")

    def delete(self, command_id: str) -> bool:
        with self._lock:
            existing = self.list_commands()
            clean_id = _SLUG_RE.sub("_", str(command_id or "").strip().lower()).strip("_")
            filtered = [c for c in existing if c.id != clean_id]
            if len(filtered) == len(existing):
                return False
            self._write_commands(filtered)
            return True


_GLOBAL_STORE: CustomCommandStore | None = None
_GLOBAL_LOCK = threading.Lock()


def get_custom_command_store() -> CustomCommandStore:
    global _GLOBAL_STORE
    with _GLOBAL_LOCK:
        if _GLOBAL_STORE is None:
            _GLOBAL_STORE = CustomCommandStore()
        return _GLOBAL_STORE

