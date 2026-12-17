import os
import stat
from pathlib import Path
import tempfile
import unittest

from pydantic import ValidationError

from open_assistant.config_manager.llm_provider import (
    LLMProvider,
    LLMProviderCreate,
    LLMProviderStore,
)


class TestLLMProviderSecurity(unittest.TestCase):
    def test_base_url_rejects_embedded_credentials_and_query_components(self):
        bad_urls = [
            "https://user:pass@example.com/v1",
            "https://example.com/v1?api_key=secret",
            "https://example.com/v1#secret",
        ]
        for url in bad_urls:
            with self.assertRaises(ValidationError):
                LLMProviderCreate(name="Bad", base_url=url)

    def test_public_settings_redact_nested_credential_like_keys(self):
        provider = LLMProvider.model_validate(
            {
                "provider_id": "safe-test",
                "name": "Safe",
                "base_url": "https://example.com/v1",
                "settings": {
                    "safe_value": "ok",
                    "api_key": "TOP_SECRET",
                    "nested": {"token": "TOKEN_SECRET", "password": "PWD_SECRET"},
                },
            }
        )
        public = provider.to_public_dict()
        self.assertEqual(public["settings"]["safe_value"], "ok")
        self.assertEqual(public["settings"]["api_key"], "***configured***")
        self.assertEqual(public["settings"]["nested"]["token"], "***configured***")
        self.assertEqual(public["settings"]["nested"]["password"], "***configured***")
        self.assertNotIn("TOP_SECRET", str(public))
        self.assertNotIn("TOKEN_SECRET", str(public))
        self.assertNotIn("PWD_SECRET", str(public))

    @unittest.skipIf(os.name == "nt", "chmod/ACL semantics differ on Windows")
    def test_provider_database_permissions_are_owner_only(self):
        with tempfile.TemporaryDirectory() as tmp:
            db_path = Path(tmp) / "providers.sqlite3"
            with LLMProviderStore(db_path) as store:
                store.create(
                    LLMProviderCreate(
                        name="Secret Provider",
                        base_url="https://example.com/v1",
                        api_key="TOP_SECRET",
                        model="model",
                    )
                )
                mode = stat.S_IMODE(db_path.stat().st_mode)
                self.assertEqual(mode & 0o077, 0)


if __name__ == "__main__":
    unittest.main()
