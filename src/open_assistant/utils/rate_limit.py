"""Lightweight in-memory sliding-window rate limiter & auth brute-force protection."""

from __future__ import annotations

import os
import time
from collections import defaultdict, deque
from typing import Deque, Dict, Tuple

from loguru import logger
from starlette.middleware.base import BaseHTTPMiddleware
from starlette.requests import Request
from starlette.responses import JSONResponse, Response

_STARTED_AT = time.monotonic()

_EXPENSIVE_PATH_PREFIXES = (
    "/asr",
    "/api/translate/region",
    "/api/analyze/document",
    "/api/models/upload",
    "/api/skills/external/",
)

_API_PATH_PREFIXES = (
    "/api/",
    "/workspaces",
    "/llm/",
    "/tts/",
    "/artifacts/",
    "/asr",
    "/live2d-models/info",
)


class RateLimitState:
    """In-memory sliding-window buckets and auth failure lockout state."""

    def __init__(
        self,
        *,
        auth_fail_limit: int = 10,
        auth_fail_window_s: float = 300.0,
        expensive_limit: int = 30,
        webhook_limit: int = 20,
        general_limit: int = 180,
        window_s: float = 60.0,
    ) -> None:
        self.auth_fail_limit = auth_fail_limit
        self.auth_fail_window_s = auth_fail_window_s
        self.expensive_limit = expensive_limit
        self.webhook_limit = webhook_limit
        self.general_limit = general_limit
        self.window_s = window_s

        self._buckets: Dict[Tuple[str, str], Deque[float]] = defaultdict(deque)
        self._auth_failures: Dict[str, Deque[float]] = defaultdict(deque)
        self._lockouts: Dict[str, float] = {}

        self.total_401: int = 0
        self.total_429: int = 0
        self._last_prune: float = time.monotonic()

    def reset(self) -> None:
        self._buckets.clear()
        self._auth_failures.clear()
        self._lockouts.clear()
        self.total_401 = 0
        self.total_429 = 0

    def _prune(self, now: float) -> None:
        if now - self._last_prune < 60.0:
            return
        self._last_prune = now
        for k in list(self._buckets.keys()):
            dq = self._buckets[k]
            while dq and now - dq[0] >= self.window_s:
                dq.popleft()
            if not dq:
                self._buckets.pop(k, None)
        for ip in list(self._auth_failures.keys()):
            dq = self._auth_failures[ip]
            while dq and now - dq[0] >= self.auth_fail_window_s:
                dq.popleft()
            if not dq:
                self._auth_failures.pop(ip, None)
        for ip in list(self._lockouts.keys()):
            if self._lockouts[ip] <= now:
                self._lockouts.pop(ip, None)

    def check_lockout(self, ip: str, now: float) -> float:
        until = self._lockouts.get(ip, 0.0)
        if until > now:
            return until - now
        self._lockouts.pop(ip, None)
        return 0.0

    def record_auth_failure(self, ip: str, path: str, now: float) -> None:
        self.total_401 += 1
        dq = self._auth_failures[ip]
        while dq and now - dq[0] >= self.auth_fail_window_s:
            dq.popleft()
        dq.append(now)
        logger.warning(
            f"[SECURITY] Failed authentication (401) from {ip} on {path} "
            f"({len(dq)}/{self.auth_fail_limit} in {int(self.auth_fail_window_s)}s)"
        )
        if len(dq) >= self.auth_fail_limit:
            self._lockouts[ip] = now + self.auth_fail_window_s
            logger.warning(
                f"[SECURITY] Temporary auth lockout ({int(self.auth_fail_window_s)}s) "
                f"engaged for {ip}"
            )

    def check_bucket(self, ip: str, bucket: str, limit: int, now: float) -> bool:
        self._prune(now)
        dq = self._buckets[(ip, bucket)]
        while dq and now - dq[0] >= self.window_s:
            dq.popleft()
        if len(dq) >= limit:
            self.total_429 += 1
            return False
        dq.append(now)
        return True

    def metrics(self) -> dict:
        now = time.monotonic()
        active_lockouts = sum(1 for until in self._lockouts.values() if until > now)
        return {
            "uptime_seconds": round(now - _STARTED_AT, 1),
            "total_401": self.total_401,
            "total_429": self.total_429,
            "active_lockouts": active_lockouts,
        }


_DEFAULT_STATE = RateLimitState()


def get_rate_limit_state() -> RateLimitState:
    return _DEFAULT_STATE


def get_security_metrics() -> dict:
    return _DEFAULT_STATE.metrics()


def _classify_bucket(path: str, state: RateLimitState) -> tuple[str, int] | None:
    if path == "/healthz":
        return None
    if path == "/api/proactive/speak":
        return ("webhook", state.webhook_limit)
    if (
        path.startswith(_EXPENSIVE_PATH_PREFIXES)
        or (path.startswith("/workspaces/") and path.endswith("/upload"))
        or (path.startswith("/api/resources/") and path.endswith(("/install", "/uninstall")))
        or (
            path.startswith("/api/manga/")
            and path.endswith(("/retranslate", "/verify", "/ocr-box", "/romanize", "/upload", "/export-chapter", "/apply-style"))
        )
        or (path.startswith("/api/routines/") and path.endswith("/run-now"))
    ):
        return ("expensive", state.expensive_limit)
    if path.startswith(_API_PATH_PREFIXES):
        return ("general", state.general_limit)
    return None


class RateLimitMiddleware(BaseHTTPMiddleware):
    """Per-IP sliding-window rate limiter + auth brute-force lockout."""

    def __init__(self, app, state: RateLimitState | None = None) -> None:
        super().__init__(app)
        self.state = state or _DEFAULT_STATE

    async def dispatch(self, request: Request, call_next) -> Response:
        if os.environ.get("OLV_DISABLE_RATE_LIMIT", "").strip() == "1":
            return await call_next(request)

        path = request.url.path or "/"
        bucket_info = _classify_bucket(path, self.state)
        if bucket_info is None:
            return await call_next(request)

        ip = (request.client.host if request.client else "") or "unknown"
        now = time.monotonic()

        retry_after = self.state.check_lockout(ip, now)
        if retry_after > 0:
            self.state.total_429 += 1
            return JSONResponse(
                status_code=429,
                content={"detail": "Too many failed authentication attempts. Try again later."},
                headers={"Retry-After": str(max(1, int(retry_after)))},
            )

        bucket_name, limit = bucket_info
        if not self.state.check_bucket(ip, bucket_name, limit, now):
            logger.warning(
                f"[SECURITY] Rate limit exceeded (429) from {ip} on {path} (bucket={bucket_name})"
            )
            return JSONResponse(
                status_code=429,
                content={"detail": f"Rate limit exceeded ({limit} requests/minute)."},
                headers={"Retry-After": "60"},
            )

        response = await call_next(request)
        if response.status_code == 401:
            self.state.record_auth_failure(ip, path, time.monotonic())
        return response

