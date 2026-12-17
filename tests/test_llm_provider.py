from pathlib import Path
import tempfile
import unittest

from pydantic import SecretStr, ValidationError

from open_assistant.config_manager.llm_provider import (
    LLMProviderCreate,
    LLMProviderStore,
    LLMProviderType,
)


class TestLLMProviderStore(unittest.TestCase):
    def test_provider_crud_persists_and_masks_api_key(self):
        with tempfile.TemporaryDirectory() as tmp:
            db_path = Path(tmp) / "providers.sqlite3"

            with LLMProviderStore(db_path) as store:
                created = store.create(
                    LLMProviderCreate(
                        name="Local Ollama",
                        provider_type=LLMProviderType.OLLAMA,
                        base_url="http://127.0.0.1:11434/v1",
                        api_key=SecretStr("secret-value"),
                        model="qwen3:14b",
                    )
                )

                self.assertTrue(created.provider_id)
                self.assertEqual(created.secret_value(), "secret-value")
                public = created.to_public_dict()
                self.assertIs(public["api_key_configured"], True)
                self.assertNotIn("secret-value", str(public))

                loaded = store.require(created.provider_id)
                self.assertEqual(loaded.model, "qwen3:14b")
                self.assertEqual(loaded.secret_value(), "secret-value")

                updated = store.update(
                    created.provider_id,
                    {"model": "qwen3:8b", "enabled": False},
                )
                self.assertEqual(updated.model, "qwen3:8b")
                self.assertIs(updated.enabled, False)
                self.assertEqual(updated.secret_value(), "secret-value")

                self.assertIs(store.delete(created.provider_id), True)
                self.assertIsNone(store.get(created.provider_id))
                self.assertIs(store.delete(created.provider_id), False)

            with LLMProviderStore(db_path) as store:
                self.assertEqual(store.list(), [])

    def test_provider_requires_http_or_https_base_url(self):
        with self.assertRaises(ValidationError):
            LLMProviderCreate(
                name="Bad URL",
                base_url="ftp://example.com/api",
            )

        with self.assertRaises(ValidationError):
            LLMProviderCreate(
                name="Bad URL",
                base_url="example.com/api",
            )

    def test_provider_allows_local_and_cloud_urls(self):
        local = LLMProviderCreate(
            name="Local",
            provider_type=LLMProviderType.LM_STUDIO,
            base_url="http://localhost:1234/v1/",
        )
        cloud = LLMProviderCreate(
            name="Cloud",
            provider_type=LLMProviderType.OPENAI_COMPATIBLE,
            base_url="https://api.example.com/v1/",
        )

        self.assertEqual(local.base_url, "http://localhost:1234/v1")
        self.assertEqual(cloud.base_url, "https://api.example.com/v1")


if __name__ == "__main__":
    unittest.main()
