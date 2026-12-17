"""Unit tests for Phase 1 & Phase 2 homelab security hardening."""

from __future__ import annotations

import hashlib
import hmac
import logging
import os
import re
import time
import unittest
from types import SimpleNamespace
from unittest.mock import AsyncMock, patch

from fastapi import FastAPI, HTTPException
from fastapi.testclient import TestClient

from src.open_assistant.routes import init_client_ws_route
from src.open_assistant.utils.net_safety import validate_outbound_url
from src.open_assistant.utils.rate_limit import RateLimitMiddleware, RateLimitState


class TestSSRFValidation(unittest.TestCase):
    def test_blocks_cloud_metadata_and_non_http_schemes(self):
        blocked = [
            "http://169.254.169.254/latest/meta-data/",
            "http://169.254.0.1/",
            "http://[fe80::1]/",
            "http://metadata.google.internal/computeMetadata/v1/",
            "http://0.0.0.0:12393/",
            "file:///etc/passwd",
            "gopher://127.0.0.1:6379/",
            "javascript:alert(1)",
        ]
        for bad_url in blocked:
            with self.subTest(url=bad_url):
                with self.assertRaises(ValueError):
                    validate_outbound_url(bad_url, allow_local=True)

    def test_allows_local_ollama_and_https_endpoints(self):
        self.assertEqual(
            validate_outbound_url("http://127.0.0.1:11434/v1", allow_local=True),
            "http://127.0.0.1:11434/v1",
        )
        self.assertEqual(
            validate_outbound_url("https://api.openai.com/v1", allow_local=True),
            "https://api.openai.com/v1",
        )
        # SEC-03: External fetch validation fails closed when require_dns=True and DNS fails
        with patch("src.open_assistant.utils.net_safety.socket.getaddrinfo", side_effect=OSError("DNS down")):
            with self.assertRaises(ValueError):
                validate_outbound_url(
                    "https://unresolvable.invalid/SKILL.md",
                    allow_local=False,
                    require_dns=True,
                )


class TestRateLimitAndAuthLockout(unittest.TestCase):
    def _build_app(self, state: RateLimitState) -> FastAPI:
        app = FastAPI()
        app.add_middleware(RateLimitMiddleware, state=state)

        @app.get("/healthz")
        async def healthz():
            return {"status": "ok"}

        @app.get("/api/test")
        async def api_test():
            return {"ok": True}

        @app.get("/api/protected")
        async def api_protected():
            raise HTTPException(status_code=401, detail="Invalid API key")

        return app

    def test_rate_limit_blocks_burst_and_allows_healthz(self):
        state = RateLimitState(general_limit=3, window_s=60.0)
        client = TestClient(self._build_app(state))
        for _ in range(3):
            self.assertEqual(client.get("/api/test").status_code, 200)
        r4 = client.get("/api/test")
        self.assertEqual(r4.status_code, 429)
        self.assertIn("Retry-After", r4.headers)
        # /healthz stays unthrottled
        self.assertEqual(client.get("/healthz").status_code, 200)

    def test_auth_failure_lockout_engages_after_threshold(self):
        state = RateLimitState(auth_fail_limit=3, auth_fail_window_s=300.0, general_limit=100)
        client = TestClient(self._build_app(state))
        for _ in range(3):
            self.assertEqual(client.get("/api/protected").status_code, 401)
        locked = client.get("/api/test")
        self.assertEqual(locked.status_code, 429)
        self.assertGreaterEqual(state.metrics()["active_lockouts"], 1)


class TestHomelabSecurityEndpoints(unittest.TestCase):
    def _make_client(self, api_key: str = "olv_initial_test_key_123456"):
        ctx = SimpleNamespace(
            system_config=SimpleNamespace(api_key=api_key),
        )
        app = FastAPI()
        router = init_client_ws_route(ctx)
        app.include_router(router)
        return TestClient(app, client=("127.0.0.1", 50000)), ctx

    def test_healthz_and_diagnostics_metrics(self):
        client, _ = self._make_client()
        hz = client.get("/healthz")
        self.assertEqual(hz.status_code, 200)
        self.assertEqual(hz.json(), {"status": "ok"})

        self.assertEqual(client.get("/api/diagnostics/metrics").status_code, 401)
        m = client.get(
            "/api/diagnostics/metrics",
            headers={"Authorization": "Bearer olv_initial_test_key_123456"},
        )
        self.assertEqual(m.status_code, 200)
        body = m.json()
        self.assertTrue(body["ok"])
        self.assertIn("total_401", body)
        self.assertIn("total_429", body)

    def test_key_rotation_invalidates_old_key(self):
        client, ctx = self._make_client("olv_old_key_abcdef")
        # Avoid touching real conf.yaml on disk during test
        with patch("src.open_assistant.routes.Path.is_file", return_value=False):
            r = client.post(
                "/api/security/rotate-key",
                headers={"Authorization": "Bearer olv_old_key_abcdef"},
            )
        self.assertEqual(r.status_code, 200)
        new_key = r.json()["api_key"]
        self.assertTrue(new_key.startswith("olv_"))
        self.assertNotEqual(new_key, "olv_old_key_abcdef")
        self.assertEqual(ctx.system_config.api_key, new_key)

        # Old key is now rejected; new key works
        self.assertEqual(
            client.get(
                "/api/diagnostics/metrics",
                headers={"Authorization": "Bearer olv_old_key_abcdef"},
            ).status_code,
            401,
        )
        self.assertEqual(
            client.get(
                "/api/diagnostics/metrics",
                headers={"Authorization": f"Bearer {new_key}"},
            ).status_code,
            200,
        )

    def test_hmac_signed_proactive_webhook_and_replay_protection(self):
        client, _ = self._make_client("olv_webhook_bearer_key")
        payload = b'{"message": "Homelab backup finished", "source": "n8n", "mode": "direct"}'
        secret = "super_secret_hmac_key"

        with patch.dict(os.environ, {"OLV_WEBHOOK_SECRET": secret}):
            # Missing signature -> 401
            r_missing = client.post(
                "/api/proactive/speak",
                content=payload,
                headers={
                    "Authorization": "Bearer olv_webhook_bearer_key",
                    "Content-Type": "application/json",
                },
            )
            self.assertEqual(r_missing.status_code, 401)

            # Expired timestamp (10 minutes old) -> 401
            old_ts = str(int(time.time() - 600))
            old_sig = "sha256=" + hmac.new(
                secret.encode(), f"{old_ts}.".encode() + payload, hashlib.sha256
            ).hexdigest()
            r_old = client.post(
                "/api/proactive/speak",
                content=payload,
                headers={
                    "Authorization": "Bearer olv_webhook_bearer_key",
                    "Content-Type": "application/json",
                    "X-Timestamp": old_ts,
                    "X-Signature-256": old_sig,
                },
            )
            self.assertEqual(r_old.status_code, 401)

            # Valid fresh signature -> 200
            now_ts = str(int(time.time()))
            good_sig = "sha256=" + hmac.new(
                secret.encode(), f"{now_ts}.".encode() + payload, hashlib.sha256
            ).hexdigest()
            with patch(
                "src.open_assistant.websocket_handler.WebSocketHandler.trigger_proactive_reminder",
                new=AsyncMock(return_value={"delivered": False, "queued": True}),
            ):
                r_ok = client.post(
                    "/api/proactive/speak",
                    content=payload,
                    headers={
                        "Authorization": "Bearer olv_webhook_bearer_key",
                        "Content-Type": "application/json",
                        "X-Timestamp": now_ts,
                        "X-Signature-256": good_sig,
                    },
                )
            self.assertEqual(r_ok.status_code, 200)
            self.assertTrue(r_ok.json()["ok"])

    def test_websocket_failed_auth_records_rate_limit_failures(self):
        from src.open_assistant.utils.rate_limit import get_rate_limit_state
        from starlette.websockets import WebSocketDisconnect

        rl = get_rate_limit_state()
        before_401 = rl.total_401
        client, _ = self._make_client("olv_ws_real_secret")
        with self.assertRaises(WebSocketDisconnect):
            with client.websocket_connect("/client-ws?api_key=wrong_key") as ws:
                ws.receive_text()
        self.assertEqual(rl.total_401, before_401 + 1)


class TestLogRedactionPattern(unittest.TestCase):
    def test_redacts_api_key_in_ws_log_line(self):
        pat = re.compile(r"(api_key=)[^&\s\"']+", re.IGNORECASE)
        line = 'WebSocket /client-ws?api_key=olv_secretToken123&foo=bar [accepted]'
        redacted = pat.sub(r"\1***", line)
        self.assertNotIn("olv_secretToken123", redacted)
        self.assertIn("api_key=***&foo=bar", redacted)


if __name__ == "__main__":
    unittest.main()

