import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace

from fastapi import FastAPI
from fastapi.testclient import TestClient

from open_assistant.resource_manager import (
    MODULE_SPECS,
    ResourceManager,
    init_resource_manager_routes,
)


class TestResourceManager(unittest.TestCase):
    def test_persistence_and_toggle(self):
        with tempfile.TemporaryDirectory() as tmp:
            state_file = Path(tmp) / "resource_modules.json"
            mgr = ResourceManager(state_path=state_file)
            self.assertTrue(mgr.is_enabled("proactive"))
            self.assertFalse(mgr.is_enabled("bilibili"))

            mgr.set_enabled("proactive", False)
            mgr.set_enabled("bilibili", True)

            mgr2 = ResourceManager(state_path=state_file)
            self.assertFalse(mgr2.is_enabled("proactive"))
            self.assertTrue(mgr2.is_enabled("bilibili"))

            snap = mgr2.snapshot()
            ids = {m["id"] for m in snap["modules"]}
            self.assertEqual(ids, set(MODULE_SPECS.keys()))
            self.assertIn("resources", snap)

    def test_routes_require_api_key_and_fail_closed(self):
        # Fail closed when api_key is empty
        ctx_empty = SimpleNamespace(
            system_config=SimpleNamespace(api_key=""),
            character_config=None,
            translate_engine=None,
        )
        app_empty = FastAPI()
        app_empty.include_router(init_resource_manager_routes(ctx_empty))
        client_empty = TestClient(app_empty)
        self.assertEqual(client_empty.get("/api/resources").status_code, 503)

        # Authenticated requests succeed; invalid keys rejected
        ctx = SimpleNamespace(
            system_config=SimpleNamespace(api_key="test-secret-key"),
            character_config=SimpleNamespace(
                tts_preprocessor_config=SimpleNamespace(
                    translator_config=SimpleNamespace(
                        translate_audio=True, translate_provider="libretranslate"
                    )
                )
            ),
            translate_engine=object(),
        )
        app = FastAPI()
        app.include_router(init_resource_manager_routes(ctx))
        client = TestClient(app)

        self.assertEqual(client.get("/api/resources").status_code, 401)
        headers = {"Authorization": "Bearer test-secret-key"}
        resp = client.get("/api/resources", headers=headers)
        self.assertEqual(resp.status_code, 200)
        data = resp.json()
        self.assertEqual(len(data["modules"]), len(MODULE_SPECS))

        # Unknown module returns 404
        self.assertEqual(
            client.post(
                "/api/resources/unknown_mod/toggle",
                json={"enabled": False},
                headers=headers,
            ).status_code,
            404,
        )

        # Toggle translation OFF clears translate_engine live
        t_resp = client.post(
            "/api/resources/translation/toggle",
            json={"enabled": False},
            headers=headers,
        )
        self.assertEqual(t_resp.status_code, 200)
        self.assertFalse(ctx.character_config.tts_preprocessor_config.translator_config.translate_audio)
        self.assertIsNone(ctx.translate_engine)

        # Restore translation ON so we don't leave test state disabled
        client.post(
            "/api/resources/translation/toggle",
            json={"enabled": True},
            headers=headers,
        )

        # SEC-06: Remote (non-loopback) clients cannot run uv pip install/uninstall
        remote_client = TestClient(app, client=("198.51.100.77", 54000))
        self.assertEqual(
            remote_client.post("/api/resources/documents/install", headers=headers).status_code,
            403,
        )
        self.assertEqual(
            remote_client.post("/api/resources/documents/uninstall", headers=headers).status_code,
            403,
        )


if __name__ == "__main__":
    unittest.main()

