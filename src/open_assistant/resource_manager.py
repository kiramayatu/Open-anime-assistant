"""Modular Feature & Resource Manager for Open Assistant.

Provides:
- Persistent enable/disable feature toggles (`data/resource_modules.json`)
- Live process RAM / system RAM / CUDA VRAM telemetry
- Safe, strictly allowlisted optional package install/uninstall (`uv pip` / `pip`)
- Authenticated FastAPI routes (`/api/resources`, `/api/resources/{id}/toggle|install|uninstall`)
"""

from __future__ import annotations

import asyncio
import importlib.metadata
import json
import os
import resource
import secrets
import shutil
import subprocess
import sys
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

from fastapi import APIRouter, Depends, HTTPException, Request, status
from fastapi.security import HTTPAuthorizationCredentials, HTTPBearer
from loguru import logger


DEFAULT_STATE_PATH = Path("data/resource_modules.json")


@dataclass(frozen=True)
class ModuleSpec:
    id: str
    name: str
    description: str
    category: str
    default_enabled: bool = True
    packages: tuple[str, ...] = field(default_factory=tuple)


# Strict allowlist of manageable modules and their optional pip packages.
# Install/uninstall routes ONLY ever act on packages declared here.
MODULE_SPECS: dict[str, ModuleSpec] = {
    "translation": ModuleSpec(
        id="translation",
        name="Translation",
        description="Translate spoken/TTS output before synthesis (LibreTranslate, DeepLX, Tencent).",
        category="Core Pipeline",
        default_enabled=True,
        packages=(),
    ),
    "proactive": ModuleSpec(
        id="proactive",
        name="Proactive Reminders & Webhooks",
        description="Allow external webhooks, calendar reminders, and idle triggers to make Hana speak proactively.",
        category="Automation",
        default_enabled=True,
        packages=(),
    ),
    "documents": ModuleSpec(
        id="documents",
        name="Document & Office Tools",
        description="Generate, preview, and parse PDF, Word (.docx), Excel (.xlsx), and PowerPoint (.pptx) files.",
        category="Optional Extras",
        default_enabled=True,
        packages=("pymupdf", "python-docx", "openpyxl", "reportlab", "python-pptx"),
    ),
    "ocr": ModuleSpec(
        id="ocr",
        name="OCR & Manga OCR",
        description="Extract text from scanned PDFs, screenshots, and Japanese manga panels.",
        category="Optional Extras",
        default_enabled=True,
        packages=("rapidocr-onnxruntime", "manga-ocr"),
    ),
    "bilibili": ModuleSpec(
        id="bilibili",
        name="Bilibili Live Streaming",
        description="Connect to Bilibili live chat rooms for VTuber stream interaction.",
        category="Optional Extras",
        default_enabled=False,
        packages=("Brotli",),
    ),
}


def _normalize_api_key(value: str | None) -> str:
    return (value or "").strip()


def _installed_package_version(pkg_name: str) -> str | None:
    try:
        return importlib.metadata.version(pkg_name)
    except importlib.metadata.PackageNotFoundError:
        return None


def get_system_resources() -> dict[str, Any]:
    """Return lightweight process RAM, host RAM, and CUDA VRAM usage (in MB)."""
    # Process RSS
    process_rss_mb: float | None = None
    try:
        # On Linux ru_maxrss is KiB; /proc/self/status VmRSS gives current RSS.
        if os.path.exists("/proc/self/status"):
            with open("/proc/self/status", "r", encoding="utf-8") as f:
                for line in f:
                    if line.startswith("VmRSS:"):
                        kb = int(line.split()[1])
                        process_rss_mb = round(kb / 1024.0, 1)
                        break
        if process_rss_mb is None:
            rss = resource.getrusage(resource.RUSAGE_SELF).ru_maxrss
            process_rss_mb = round(
                rss / (1024.0 * 1024.0) if sys.platform == "darwin" else rss / 1024.0,
                1,
            )
    except Exception:
        process_rss_mb = None

    # Host RAM (Linux /proc/meminfo)
    ram_total_mb: float | None = None
    ram_available_mb: float | None = None
    try:
        if os.path.exists("/proc/meminfo"):
            mem: dict[str, int] = {}
            with open("/proc/meminfo", "r", encoding="utf-8") as f:
                for line in f:
                    parts = line.split()
                    if len(parts) >= 2:
                        mem[parts[0].rstrip(":")] = int(parts[1])
            if "MemTotal" in mem:
                ram_total_mb = round(mem["MemTotal"] / 1024.0, 1)
            if "MemAvailable" in mem:
                ram_available_mb = round(mem["MemAvailable"] / 1024.0, 1)
    except Exception:
        pass

    # CUDA VRAM (optional — do not import torch if not already loaded to avoid startup cost)
    vram_used_mb: float | None = None
    vram_total_mb: float | None = None
    try:
        torch_mod = sys.modules.get("torch")
        if torch_mod is not None and torch_mod.cuda.is_available():
            free_b, total_b = torch_mod.cuda.mem_get_info()
            vram_total_mb = round(total_b / (1024.0 * 1024.0), 1)
            vram_used_mb = round((total_b - free_b) / (1024.0 * 1024.0), 1)
    except Exception:
        pass

    return {
        "processRssMb": process_rss_mb,
        "ramTotalMb": ram_total_mb,
        "ramAvailableMb": ram_available_mb,
        "vramUsedMb": vram_used_mb,
        "vramTotalMb": vram_total_mb,
    }


class ResourceManager:
    """Stores persistent feature toggle states and executes safe package operations."""

    def __init__(self, state_path: Path = DEFAULT_STATE_PATH):
        self.state_path = state_path
        self._enabled: dict[str, bool] = {
            mod_id: spec.default_enabled for mod_id, spec in MODULE_SPECS.items()
        }
        self._pkg_lock = asyncio.Lock()
        self._busy_module: str | None = None
        self._load()

    def _load(self) -> None:
        if not self.state_path.is_file():
            return
        try:
            raw = json.loads(self.state_path.read_text(encoding="utf-8"))
            saved = raw.get("enabled") if isinstance(raw, dict) else None
            if isinstance(saved, dict):
                for mod_id in MODULE_SPECS:
                    if isinstance(saved.get(mod_id), bool):
                        self._enabled[mod_id] = saved[mod_id]
        except Exception as exc:
            logger.warning(f"Failed to load resource module state: {exc}")

    def _save(self) -> None:
        self.state_path.parent.mkdir(parents=True, exist_ok=True)
        tmp = self.state_path.with_suffix(".tmp")
        payload = json.dumps({"enabled": self._enabled}, indent=2)
        tmp.write_text(payload, encoding="utf-8")
        try:
            os.chmod(tmp, 0o600)
        except OSError:
            pass
        os.replace(tmp, self.state_path)

    def is_enabled(self, module_id: str) -> bool:
        if module_id not in MODULE_SPECS:
            return True
        return self._enabled.get(module_id, MODULE_SPECS[module_id].default_enabled)

    def set_enabled(self, module_id: str, enabled: bool) -> bool:
        if module_id not in MODULE_SPECS:
            raise KeyError(f"Unknown module: {module_id}")
        self._enabled[module_id] = bool(enabled)
        self._save()
        return self._enabled[module_id]

    def describe_module(self, module_id: str) -> dict[str, Any]:
        spec = MODULE_SPECS[module_id]
        pkg_statuses = []
        for pkg in spec.packages:
            ver = _installed_package_version(pkg)
            pkg_statuses.append(
                {
                    "name": pkg,
                    "installed": ver is not None,
                    "version": ver,
                }
            )
        has_packages = len(spec.packages) > 0
        installed_count = sum(1 for p in pkg_statuses if p["installed"])
        all_installed = (not has_packages) or (installed_count == len(pkg_statuses))
        any_installed = installed_count > 0
        return {
            "id": spec.id,
            "name": spec.name,
            "description": spec.description,
            "category": spec.category,
            "enabled": self.is_enabled(module_id),
            "canInstall": has_packages,
            "installed": all_installed,
            "anyInstalled": any_installed,
            "packages": pkg_statuses,
            "busy": self._busy_module == module_id,
        }

    def snapshot(self) -> dict[str, Any]:
        return {
            "resources": get_system_resources(),
            "modules": [self.describe_module(mid) for mid in MODULE_SPECS],
            "busyModule": self._busy_module,
        }

    async def run_package_action(self, module_id: str, action: str) -> dict[str, Any]:
        if module_id not in MODULE_SPECS:
            raise KeyError(f"Unknown module: {module_id}")
        spec = MODULE_SPECS[module_id]
        if not spec.packages:
            raise ValueError(f"Module '{module_id}' has no optional packages to {action}.")
        if action not in ("install", "uninstall"):
            raise ValueError(f"Unsupported package action: {action}")

        if self._pkg_lock.locked():
            raise RuntimeError("Another package install/uninstall is already in progress.")

        async with self._pkg_lock:
            self._busy_module = module_id
            try:
                uv_bin = shutil.which("uv")
                if uv_bin:
                    if action == "install":
                        cmd = [uv_bin, "pip", "install", "--python", sys.executable, *spec.packages]
                    else:
                        cmd = [uv_bin, "pip", "uninstall", "--python", sys.executable, *spec.packages]
                else:
                    if action == "install":
                        cmd = [sys.executable, "-m", "pip", "install", *spec.packages]
                    else:
                        cmd = [sys.executable, "-m", "pip", "uninstall", "-y", *spec.packages]

                logger.info(f"Resource Manager: {action}ing optional packages for '{module_id}'")
                proc = await asyncio.to_thread(
                    subprocess.run,
                    cmd,
                    capture_output=True,
                    text=True,
                    timeout=300,
                )
                if proc.returncode != 0:
                    err_tail = (proc.stderr or proc.stdout or "Package command failed").strip()[-400:]
                    logger.warning(f"Resource Manager {action} failed for {module_id}: {err_tail}")
                    raise RuntimeError(
                        f"Failed to {action} packages for '{spec.name}'. Check server logs for details."
                    )

                if action == "uninstall":
                    self.set_enabled(module_id, False)
                else:
                    self.set_enabled(module_id, True)
                return self.describe_module(module_id)
            finally:
                self._busy_module = None


_GLOBAL_RESOURCE_MANAGER: ResourceManager | None = None


def get_resource_manager() -> ResourceManager:
    global _GLOBAL_RESOURCE_MANAGER
    if _GLOBAL_RESOURCE_MANAGER is None:
        _GLOBAL_RESOURCE_MANAGER = ResourceManager()
    return _GLOBAL_RESOURCE_MANAGER


def _apply_runtime_toggle(default_context_cache, module_id: str, enabled: bool) -> None:
    """Apply live in-memory toggle effects without requiring a server restart."""
    if default_context_cache is None:
        return
    if module_id == "translation":
        char_cfg = getattr(default_context_cache, "character_config", None)
        tts_pre = getattr(char_cfg, "tts_preprocessor_config", None)
        trans_cfg = getattr(tts_pre, "translator_config", None)
        if trans_cfg is not None:
            trans_cfg.translate_audio = bool(enabled)
        if not enabled:
            default_context_cache.translate_engine = None
        else:
            init_trans = getattr(default_context_cache, "init_translate", None)
            if callable(init_trans) and trans_cfg is not None:
                try:
                    init_trans(trans_cfg)
                except Exception as exc:
                    logger.warning(f"Could not re-initialize translator live: {exc}")


def init_resource_manager_routes(default_context_cache) -> APIRouter:
    """Create authenticated Resource Manager routes (`/api/resources/...`)."""
    router = APIRouter(prefix="/api/resources", tags=["resources"])
    security = HTTPBearer(auto_error=False)
    manager = get_resource_manager()

    # Sync initial translation toggle state with runtime context on startup
    if default_context_cache is not None:
        _apply_runtime_toggle(
            default_context_cache, "translation", manager.is_enabled("translation")
        )

    async def verify_api_key(
        credentials: HTTPAuthorizationCredentials = Depends(security),
    ) -> None:
        expected_api_key = _normalize_api_key(
            getattr(getattr(default_context_cache, "system_config", None), "api_key", None)
        )
        if not expected_api_key:
            raise HTTPException(
                status_code=status.HTTP_503_SERVICE_UNAVAILABLE,
                detail="Server API key is not configured",
            )
        provided = _normalize_api_key(credentials.credentials if credentials else None)
        if not credentials or not secrets.compare_digest(provided, expected_api_key):
            raise HTTPException(
                status_code=status.HTTP_401_UNAUTHORIZED,
                detail="Invalid or Missing API Key",
                headers={"WWW-Authenticate": "Bearer"},
            )

    @router.get("", dependencies=[Depends(verify_api_key)])
    async def list_resources() -> dict[str, Any]:
        return manager.snapshot()

    @router.post("/{module_id}/toggle", dependencies=[Depends(verify_api_key)])
    async def toggle_resource(module_id: str, request: Request) -> dict[str, Any]:
        if module_id not in MODULE_SPECS:
            raise HTTPException(status_code=404, detail=f"Unknown module '{module_id}'")
        try:
            body = await request.json()
        except Exception as exc:
            raise HTTPException(status_code=400, detail="Invalid JSON body") from exc
        if not isinstance(body, dict) or not isinstance(body.get("enabled"), bool):
            raise HTTPException(status_code=422, detail="Expected JSON body {'enabled': true|false}")

        enabled = manager.set_enabled(module_id, body["enabled"])
        _apply_runtime_toggle(default_context_cache, module_id, enabled)
        return {
            "ok": True,
            "module": manager.describe_module(module_id),
            "resources": get_system_resources(),
        }

    def _require_loopback_for_pip(request: Request) -> None:
        if os.environ.get("OLV_ALLOW_REMOTE_PIP", "").strip() == "1":
            return
        host = (request.client.host if request.client else "") or ""
        if host not in {"127.0.0.1", "::1", "localhost"}:
            logger.warning(f"[SECURITY] Blocked non-loopback package install/uninstall from {host}")
            raise HTTPException(
                status_code=403,
                detail="Installing or uninstalling Python packages is restricted to localhost.",
            )

    @router.post("/{module_id}/install", dependencies=[Depends(verify_api_key)])
    async def install_resource_packages(module_id: str, request: Request) -> dict[str, Any]:
        _require_loopback_for_pip(request)
        if module_id not in MODULE_SPECS:
            raise HTTPException(status_code=404, detail=f"Unknown module '{module_id}'")
        try:
            mod = await manager.run_package_action(module_id, "install")
            _apply_runtime_toggle(default_context_cache, module_id, True)
            return {"ok": True, "module": mod, "resources": get_system_resources()}
        except ValueError as exc:
            raise HTTPException(status_code=400, detail=str(exc)) from exc
        except RuntimeError as exc:
            raise HTTPException(status_code=409, detail=str(exc)) from exc

    @router.post("/{module_id}/uninstall", dependencies=[Depends(verify_api_key)])
    async def uninstall_resource_packages(module_id: str, request: Request) -> dict[str, Any]:
        _require_loopback_for_pip(request)
        if module_id not in MODULE_SPECS:
            raise HTTPException(status_code=404, detail=f"Unknown module '{module_id}'")
        try:
            mod = await manager.run_package_action(module_id, "uninstall")
            _apply_runtime_toggle(default_context_cache, module_id, False)
            return {"ok": True, "module": mod, "resources": get_system_resources()}
        except ValueError as exc:
            raise HTTPException(status_code=400, detail=str(exc)) from exc
        except RuntimeError as exc:
            raise HTTPException(status_code=409, detail=str(exc)) from exc

    return router

