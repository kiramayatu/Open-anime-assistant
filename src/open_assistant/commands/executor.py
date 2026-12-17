"""Cross-platform (Windows + Linux) installed-app detection and shell-free command execution."""

from __future__ import annotations

from dataclasses import dataclass
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
from typing import Dict, List, Optional, Tuple
from urllib.parse import quote_plus, urlparse

from loguru import logger

from .store import (
    ActionType,
    CommandTarget,
    CustomCommand,
    validate_safe_launch_arg,
    validate_safe_launch_binary_spec,
)

# Cross-platform fallback binary aliases so "google-chrome" or "chrome.exe" finds common installs
_LINUX_ALIASES: Dict[str, Tuple[str, ...]] = {
    "google-chrome": ("google-chrome", "google-chrome-stable", "chromium", "chromium-browser"),
    "chrome": ("google-chrome", "google-chrome-stable", "chromium", "chromium-browser"),
    "brave": ("brave-browser", "brave", "com.brave.Browser"),
    "brave-browser": ("brave-browser", "brave", "com.brave.Browser"),
    "firefox": ("firefox", "org.mozilla.firefox"),
    "code": ("code", "codium", "com.visualstudio.code"),
    "vscode": ("code", "codium", "com.visualstudio.code"),
    "steam": ("steam", "com.valvesoftware.Steam"),
    "spotify": ("spotify", "com.spotify.Client"),
    "discord": ("discord", "com.discordapp.Discord"),
    "obs": ("obs", "com.obsproject.Studio"),
    "vlc": ("vlc", "org.videolan.VLC"),
    "terminal": ("gnome-terminal", "konsole", "xfce4-terminal", "kitty", "alacritty", "x-terminal-emulator"),
}

_WINDOWS_KNOWN_PATHS: Dict[str, Tuple[str, ...]] = {
    "chrome.exe": (
        r"%ProgramFiles%\Google\Chrome\Application\chrome.exe",
        r"%ProgramFiles(x86)%\Google\Chrome\Application\chrome.exe",
        r"%LocalAppData%\Google\Chrome\Application\chrome.exe",
    ),
    "brave.exe": (
        r"%ProgramFiles%\BraveSoftware\Brave-Browser\Application\brave.exe",
        r"%LocalAppData%\BraveSoftware\Brave-Browser\Application\brave.exe",
    ),
    "msedge.exe": (
        r"%ProgramFiles(x86)%\Microsoft\Edge\Application\msedge.exe",
        r"%ProgramFiles%\Microsoft\Edge\Application\msedge.exe",
    ),
    "firefox.exe": (
        r"%ProgramFiles%\Mozilla Firefox\firefox.exe",
        r"%ProgramFiles(x86)%\Mozilla Firefox\firefox.exe",
    ),
    "code.exe": (
        r"%LocalAppData%\Programs\Microsoft VS Code\Code.exe",
        r"%ProgramFiles%\Microsoft VS Code\Code.exe",
    ),
    "steam.exe": (
        r"%ProgramFiles(x86)%\Steam\steam.exe",
        r"%ProgramFiles%\Steam\steam.exe",
    ),
    "spotify.exe": (r"%AppData%\Spotify\Spotify.exe",),
    "discord.exe": (r"%LocalAppData%\Discord\Update.exe",),
    "obs64.exe": (r"%ProgramFiles%\obs-studio\bin\64bit\obs64.exe",),
    "vlc.exe": (r"%ProgramFiles%\VideoLAN\VLC\vlc.exe",),
}


@dataclass
class AppInstallStatus:
    installed: bool
    resolved_path: Optional[str] = None
    method: str = "none"  # path | which | flatpak | snap | win_known | win_registry | none
    platform: str = sys.platform

    def to_dict(self) -> dict:
        return {
            "installed": self.installed,
            "resolved_path": self.resolved_path,
            "method": self.method,
            "platform": self.platform,
        }


@dataclass
class CommandExecutionResult:
    ok: bool
    installed: bool
    spoken_reply: str
    resolved_url: Optional[str] = None
    resolved_path: Optional[str] = None
    error: Optional[str] = None


def _lookup_windows_app_paths_registry(exe_name: str) -> Optional[str]:
    if not sys.platform.startswith("win"):
        return None
    try:
        import winreg  # type: ignore

        key_name = exe_name if exe_name.lower().endswith(".exe") else f"{exe_name}.exe"
        subkey = rf"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\{key_name}"
        for hive in (winreg.HKEY_CURRENT_USER, winreg.HKEY_LOCAL_MACHINE):
            try:
                with winreg.OpenKey(hive, subkey) as k:
                    val, _ = winreg.QueryValueEx(k, "")
                    if isinstance(val, str):
                        candidate = Path(os.path.expandvars(val.strip().strip('"')))
                        if candidate.is_file():
                            return str(candidate)
            except OSError:
                continue
    except Exception:
        pass
    return None


def check_app_installed(target: CommandTarget) -> AppInstallStatus:
    """Check whether a launch_app target is installed on the current Windows or Linux machine."""
    is_win = sys.platform.startswith("win")
    spec = (target.windows if is_win else target.linux).strip()
    if not spec:
        return AppInstallStatus(installed=False, method="unconfigured")

    expanded = os.path.expanduser(os.path.expandvars(spec))
    p = Path(expanded)

    # 1. Explicit filesystem path
    if "/" in expanded or "\\" in expanded or p.is_absolute():
        if p.is_file() and (is_win or os.access(p, os.X_OK)):
            return AppInstallStatus(installed=True, resolved_path=str(p), method="path")
        return AppInstallStatus(installed=False, method="none")

    if is_win:
        candidates = [spec]
        if not spec.lower().endswith(".exe"):
            candidates.append(f"{spec}.exe")
        for cand in candidates:
            hit = shutil.which(cand)
            if hit:
                return AppInstallStatus(installed=True, resolved_path=hit, method="which")
            for tmpl in _WINDOWS_KNOWN_PATHS.get(cand.lower(), ()):
                kp = Path(os.path.expandvars(tmpl))
                if kp.is_file():
                    return AppInstallStatus(installed=True, resolved_path=str(kp), method="win_known")
            reg_hit = _lookup_windows_app_paths_registry(cand)
            if reg_hit:
                return AppInstallStatus(installed=True, resolved_path=reg_hit, method="win_registry")
        return AppInstallStatus(installed=False, method="none")

    # Linux / POSIX resolution: PATH aliases -> Flatpak exports -> Snap
    aliases = _LINUX_ALIASES.get(spec.lower(), (spec,))
    flatpak_dirs = [
        Path.home() / ".local/share/flatpak/exports/bin",
        Path("/var/lib/flatpak/exports/bin"),
    ]
    snap_dir = Path("/snap/bin")

    for cand in aliases:
        hit = shutil.which(cand)
        if hit:
            return AppInstallStatus(installed=True, resolved_path=hit, method="which")
        for fp_dir in flatpak_dirs:
            fp_bin = fp_dir / cand
            if fp_bin.is_file() and os.access(fp_bin, os.X_OK):
                return AppInstallStatus(installed=True, resolved_path=str(fp_bin), method="flatpak")
        snap_bin = snap_dir / cand
        if snap_bin.is_file() and os.access(snap_bin, os.X_OK):
            return AppInstallStatus(installed=True, resolved_path=str(snap_bin), method="snap")

    return AppInstallStatus(installed=False, method="none")


def check_command_availability(cmd: CustomCommand) -> dict:
    """Return UI-friendly installation/availability status for any CustomCommand."""
    if cmd.action_type is ActionType.LAUNCH_APP:
        return check_app_installed(cmd.target).to_dict()
    return {
        "installed": True,
        "resolved_path": None,
        "method": cmd.action_type.value,
        "platform": sys.platform,
    }


def build_resolved_url(template_url: str, query: str = "") -> str:
    """Safely substitute URL-encoded {query} into an http(s) URL template."""
    encoded_q = quote_plus(str(query or "").strip())
    resolved = re.sub(r"\{query\}", encoded_q, template_url.strip(), flags=re.IGNORECASE)
    parsed = urlparse(resolved)
    if (parsed.scheme or "").lower() not in ("http", "https") or not parsed.netloc:
        raise ValueError("Resolved URL must use http:// or https://.")
    return resolved


def format_spoken_reply(cmd: CustomCommand, query: str = "") -> str:
    base = cmd.reply_text.strip() or f"Running {cmd.name}!"
    if query:
        return re.sub(r"\{query\}", query, base, flags=re.IGNORECASE)
    return base.replace("{query}", "").strip()


def _trigger_media_control_local(media_action: str) -> bool:
    if sys.platform.startswith("win"):
        # Win32 virtual-key codes for media control (zero PowerShell / cmd.exe spawning)
        vk_map = {
            "play_pause": 0xB3,  # VK_MEDIA_PLAY_PAUSE
            "next": 0xB0,        # VK_MEDIA_NEXT_TRACK
            "previous": 0xB1,    # VK_MEDIA_PREV_TRACK
            "mute": 0xAD,        # VK_VOLUME_MUTE
        }
        vk = vk_map.get(media_action)
        if vk is None:
            return False
        try:
            import ctypes

            user32 = ctypes.windll.user32  # type: ignore[attr-defined]
            user32.keybd_event(vk, 0, 0, 0)
            user32.keybd_event(vk, 0, 2, 0)
            return True
        except Exception:
            return False

    # Linux: prefer playerctl, fallback to xdotool XF86 keys if available
    pctl = shutil.which("playerctl")
    if pctl:
        act_map = {
            "play_pause": "play-pause",
            "next": "next",
            "previous": "previous",
        }
        if media_action in act_map:
            res = subprocess.run(
                [pctl, act_map[media_action]],
                capture_output=True,
                timeout=3,
                check=False,
            )
            return res.returncode == 0
    if media_action == "mute":
        pactl = shutil.which("pactl")
        if pactl:
            res = subprocess.run(
                [pactl, "set-sink-mute", "@DEFAULT_SINK@", "toggle"],
                capture_output=True,
                timeout=3,
                check=False,
            )
            return res.returncode == 0
    return False


def execute_command_locally(
    cmd: CustomCommand, *, query: str = "", open_browser_locally: bool = False
) -> CommandExecutionResult:
    """Execute a CustomCommand directly on the local host without any shell invocation."""
    if cmd.action_type is ActionType.OPEN_URL:
        try:
            url = build_resolved_url(cmd.target.url, query=query)
        except ValueError as exc:
            return CommandExecutionResult(
                ok=False,
                installed=True,
                spoken_reply="Sorry, that command has an invalid web link.",
                error=str(exc),
            )
        if open_browser_locally:
            try:
                import webbrowser

                webbrowser.open(url, new=2)
            except Exception as exc:
                logger.warning(f"Local browser open failed: {exc}")
        return CommandExecutionResult(
            ok=True,
            installed=True,
            spoken_reply=format_spoken_reply(cmd, query=query),
            resolved_url=url,
        )

    if cmd.action_type is ActionType.LAUNCH_APP:
        try:
            validate_safe_launch_binary_spec(cmd.target.windows)
            validate_safe_launch_binary_spec(cmd.target.linux)
            for a in cmd.target.args:
                validate_safe_launch_arg(a)
        except ValueError as exc:
            return CommandExecutionResult(
                ok=False,
                installed=False,
                spoken_reply=f"Sorry, {cmd.name} uses a blocked executable or argument.",
                error=str(exc),
            )
        status = check_app_installed(cmd.target)
        if not status.installed or not status.resolved_path:
            return CommandExecutionResult(
                ok=False,
                installed=False,
                spoken_reply=f"I couldn't find {cmd.name} installed on this computer.",
                error="Application not installed",
            )
        # Re-validate resolved realpath so symlinks pointing to bash/python/powershell are blocked
        try:
            real_exe = os.path.realpath(status.resolved_path)
            validate_safe_launch_binary_spec(status.resolved_path)
            validate_safe_launch_binary_spec(real_exe)
        except ValueError as exc:
            logger.warning(f"[SECURITY] Blocked launch_app symlink/interpreter target '{status.resolved_path}': {exc}")
            return CommandExecutionResult(
                ok=False,
                installed=False,
                spoken_reply=f"Sorry, {cmd.name} points to a restricted system interpreter.",
                error=str(exc),
            )
        argv: List[str] = [status.resolved_path, *cmd.target.args]
        try:
            popen_kwargs: dict = {
                "stdin": subprocess.DEVNULL,
                "stdout": subprocess.DEVNULL,
                "stderr": subprocess.DEVNULL,
            }
            if sys.platform.startswith("win"):
                popen_kwargs["creationflags"] = (
                    getattr(subprocess, "DETACHED_PROCESS", 0)
                    | getattr(subprocess, "CREATE_NEW_PROCESS_GROUP", 0)
                )
                # Discord's Update.exe launches via --processStart Discord.exe
                if (
                    status.resolved_path.lower().endswith("discord\\update.exe")
                    and not cmd.target.args
                ):
                    argv = [status.resolved_path, "--processStart", "Discord.exe"]
            else:
                popen_kwargs["start_new_session"] = True
            subprocess.Popen(argv, **popen_kwargs)
            return CommandExecutionResult(
                ok=True,
                installed=True,
                spoken_reply=format_spoken_reply(cmd),
                resolved_path=status.resolved_path,
            )
        except Exception as exc:
            logger.warning(f"Failed to launch app '{cmd.name}': {exc}")
            return CommandExecutionResult(
                ok=False,
                installed=True,
                spoken_reply=f"Sorry, I couldn't launch {cmd.name}.",
                error="Process launch failed",
            )

    if cmd.action_type is ActionType.MEDIA_CONTROL:
        ok = _trigger_media_control_local(cmd.target.media_action)
        return CommandExecutionResult(
            ok=ok,
            installed=True,
            spoken_reply=(
                format_spoken_reply(cmd)
                if ok
                else "I couldn't find an active media player to control."
            ),
        )

    return CommandExecutionResult(
        ok=True,
        installed=True,
        spoken_reply=format_spoken_reply(cmd, query=query),
    )

