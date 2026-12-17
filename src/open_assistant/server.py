"""
Open Assistant Server
========================
This module contains the WebSocket server for Open Assistant, which handles
the WebSocket connections, serves static files, and manages the web tool.
It uses FastAPI for the server and Starlette for static file serving.
"""

import os
import shutil

from fastapi import FastAPI
from starlette.middleware.cors import CORSMiddleware
from starlette.responses import Response
from starlette.staticfiles import StaticFiles as StarletteStaticFiles

from .routes import init_client_ws_route, init_webtool_routes, init_proxy_route, init_artifact_download_routes
from .llm_provider_routes import init_llm_provider_routes
from .tts_provider_routes import init_tts_provider_routes
from .mcp_routes import init_mcp_routes
from .avatar_manager import init_avatar_model_routes
from .resource_manager import init_resource_manager_routes
from .manga_routes import init_manga_routes
from .routine_routes import init_routine_routes
from .routines import RoutineScheduler
from .service_context import ServiceContext
from .config_manager.utils import Config


# Create a custom StaticFiles class that adds CORS headers respecting configured origins
class CORSStaticFiles(StarletteStaticFiles):
    """
    Static files handler that applies origin-checked CORS headers to responses.
    Needed because Starlette StaticFiles might bypass standard middleware.
    """

    def __init__(
        self,
        *args,
        allowed_origins: list[str] | None = None,
        origin_regex: str | None = None,
        **kwargs,
    ):
        super().__init__(*args, **kwargs)
        import re

        self._allowed_origins = set(allowed_origins or [])
        self._allow_all = "*" in self._allowed_origins
        self._origin_re = re.compile(origin_regex) if origin_regex else None

    def _resolve_cors_origin(self, scope) -> str | None:
        if self._allow_all:
            return "*"
        origin = None
        for key, value in scope.get("headers", ()):
            if key.lower() == b"origin":
                origin = value.decode("latin-1", errors="ignore").strip()
                break
        if not origin:
            return None
        if origin in self._allowed_origins or origin in (
            "tauri://localhost",
            "http://tauri.localhost",
            "https://tauri.localhost",
        ):
            return origin
        if self._origin_re and self._origin_re.match(origin):
            return origin
        return None

    async def get_response(self, path: str, scope):
        response = await super().get_response(path, scope)

        cors_origin = self._resolve_cors_origin(scope)
        if cors_origin:
            response.headers["Access-Control-Allow-Origin"] = cors_origin
            if cors_origin != "*":
                response.headers["Vary"] = "Origin"
            response.headers["Access-Control-Allow-Methods"] = "GET, OPTIONS"
            response.headers["Access-Control-Allow-Headers"] = "*"
        response.headers["X-Content-Type-Options"] = "nosniff"

        if path.endswith(".js"):
            response.headers["Content-Type"] = "application/javascript"

        return response


class AvatarStaticFiles(CORSStaticFiles):
    """
    Avatar files handler with security restrictions and CORS headers
    """

    async def get_response(self, path: str, scope):
        allowed_extensions = (".jpg", ".jpeg", ".png", ".gif", ".webp")
        if not any(path.lower().endswith(ext) for ext in allowed_extensions):
            return Response("Forbidden file type", status_code=403)
        response = await super().get_response(path, scope)
        response.headers["X-Content-Type-Options"] = "nosniff"
        return response


class CacheStaticFiles(StarletteStaticFiles):
    """
    Audio cache handler restricting served files to audio formats without wildcard CORS.
    """

    async def get_response(self, path: str, scope):
        allowed_extensions = (".wav", ".mp3", ".ogg", ".opus", ".flac")
        if not any(path.lower().endswith(ext) for ext in allowed_extensions):
            return Response("Forbidden file type", status_code=403)
        response = await super().get_response(path, scope)
        response.headers["X-Content-Type-Options"] = "nosniff"
        response.headers["Cache-Control"] = "private, no-store"
        return response


class WebSocketServer:
    """
    API server for Open Assistant. This contains the websocket endpoint for the client, hosts the web tool, and serves static files.

    Creates and configures a FastAPI app, registers all routes
    (WebSocket, web tools, proxy) and mounts static assets with CORS.

    Args:
        config (Config): Application configuration containing system settings.
        default_context_cache (ServiceContext, optional):
            Pre‑initialized service context for sessions' service context to reference to.
            **If omitted, `initialize()` method needs to be called to load service context.**

    Notes:
        - If default_context_cache is omitted, call `await initialize()` to load service context cache.
        - Use `clean_cache()` to clear and recreate the local cache directory.
    """

    def __init__(self, config: Config, default_context_cache: ServiceContext = None):
        self.app = FastAPI(title="Open Assistant Server")  # Added title for clarity
        self.config = config
        self.default_context_cache = (
            default_context_cache or ServiceContext()
        )  # Use provided context or initialize a new empty one waiting to be loaded
        # It will be populated during the initialize method call

        # Add global CORS middleware
        system_config = self.config.system_config
        configured_origins = (
            list(system_config.allowed_origins)
            if hasattr(system_config, "allowed_origins") and system_config.allowed_origins
            else [
                "http://localhost:12393",
                "http://127.0.0.1:12393",
                "https://localhost:12393",
                "https://127.0.0.1:12393",
                "http://localhost:3000",
            ]
        )
        env_origins = [
            o.strip()
            for o in os.environ.get("OLV_ALLOWED_ORIGINS", "").split(",")
            if o.strip()
        ]
        tauri_origins = [
            "tauri://localhost",
            "http://tauri.localhost",
            "https://tauri.localhost",
        ]
        allowed_origins = list(dict.fromkeys(configured_origins + env_origins + ([] if "*" in configured_origins else tauri_origins)))
        # Default to loopback-only CORS; opt-in private LAN/Tailscale regex via OLV_ALLOW_LAN_ORIGINS=1
        # (or specify exact remote origins in OLV_ALLOWED_ORIGINS, e.g. https://hana.tailnet.ts.net).
        allow_lan = os.environ.get("OLV_ALLOW_LAN_ORIGINS", "").strip().lower() in {
            "1",
            "true",
            "yes",
        }
        if "*" in allowed_origins:
            origin_regex = None
        elif allow_lan:
            origin_regex = r"^https?://(localhost|127\.0\.0\.1|\[::1\]|192\.168\.\d{1,3}\.\d{1,3}|10\.\d{1,3}\.\d{1,3}\.\d{1,3}|172\.(1[6-9]|2\d|3[0-1])\.\d{1,3}\.\d{1,3}|100\.(6[4-9]|[7-9]\d|1[01]\d|12[0-7])\.\d{1,3}\.\d{1,3})(:\d+)?$"
        else:
            origin_regex = r"^https?://(localhost|127\.0\.0\.1|\[::1\])(:\d+)?$"

        from .utils.rate_limit import RateLimitMiddleware

        self.app.add_middleware(RateLimitMiddleware)
        self.app.add_middleware(
            CORSMiddleware,
            allow_origins=allowed_origins,
            allow_origin_regex=origin_regex,
            allow_credentials="*" not in allowed_origins,
            allow_methods=["GET", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"],
            allow_headers=["Authorization", "Content-Type", "X-Requested-With", "X-Signature-256", "X-Timestamp"],
        )

        # Include routes, passing the context instance
        # The context will be populated during the initialize step
        self.app.include_router(
            init_client_ws_route(default_context_cache=self.default_context_cache),
        )
        self.app.include_router(
            init_webtool_routes(default_context_cache=self.default_context_cache),
        )
        self.app.include_router(
            init_artifact_download_routes(default_context_cache=self.default_context_cache),
        )
        self.app.include_router(
            init_llm_provider_routes(default_context_cache=self.default_context_cache),
        )
        self.app.include_router(
            init_tts_provider_routes(default_context_cache=self.default_context_cache),
        )
        self.app.include_router(
            init_mcp_routes(default_context_cache=self.default_context_cache),
        )
        self.app.include_router(
            init_avatar_model_routes(default_context_cache=self.default_context_cache),
        )
        self.app.include_router(
            init_resource_manager_routes(default_context_cache=self.default_context_cache),
        )
        self.app.include_router(
            init_manga_routes(default_context_cache=self.default_context_cache),
        )
        ws_handler_ref = getattr(self.default_context_cache, "_ws_handler", None)
        self.app.include_router(
            init_routine_routes(
                default_context_cache=self.default_context_cache,
                ws_handler=ws_handler_ref,
            ),
        )
        self._routine_scheduler = RoutineScheduler(
            default_context_cache=self.default_context_cache,
            ws_handler=ws_handler_ref,
        )

        @self.app.on_event("startup")
        async def _start_routine_scheduler():
            self._routine_scheduler.start()

        @self.app.on_event("shutdown")
        async def _stop_routine_scheduler():
            await self._routine_scheduler.stop()

        # Initialize and include proxy routes if proxy is enabled
        if hasattr(system_config, "enable_proxy") and system_config.enable_proxy:
            self.app.include_router(
                init_proxy_route(default_context_cache=self.default_context_cache),
            )

        # Mount cache directory first (to ensure audio file access)
        if not os.path.exists("cache"):
            os.makedirs("cache")
        self.app.mount(
            "/cache",
            CacheStaticFiles(directory="cache"),
            name="cache",
        )

        # Mount static files with origin-checked CORS handlers
        cors_kwargs = {
            "allowed_origins": allowed_origins,
            "origin_regex": origin_regex,
        }
        self.app.mount(
            "/live2d-models",
            CORSStaticFiles(directory="live2d-models", **cors_kwargs),
            name="live2d-models",
        )
        self.app.mount(
            "/bg",
            CORSStaticFiles(directory="backgrounds", **cors_kwargs),
            name="backgrounds",
        )
        self.app.mount(
            "/avatars",
            AvatarStaticFiles(directory="avatars", **cors_kwargs),
            name="avatars",
        )

        # Mount web tool directory separately from frontend
        self.app.mount(
            "/web-tool",
            CORSStaticFiles(directory="web_tool", html=True, **cors_kwargs),
            name="web_tool",
        )

        # Mount main frontend last (as catch-all)
        self.app.mount(
            "/",
            CORSStaticFiles(directory="frontend", html=True, **cors_kwargs),
            name="frontend",
        )

    async def initialize(self):
        """Asynchronously load the service context from config.
        Calling this function is needed if default_context_cache was not provided to the constructor."""
        await self.default_context_cache.load_from_config(self.config)

    @staticmethod
    def clean_cache():
        """Clean the cache directory by removing and recreating it."""
        cache_dir = "cache"
        if os.path.exists(cache_dir):
            shutil.rmtree(cache_dir)
            os.makedirs(cache_dir)
