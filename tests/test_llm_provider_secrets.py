import os
import sqlite3
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from open_assistant.config_manager.llm_provider import (
    LLMProviderCreate,
    LLMProviderStore,
)
from open_assistant.config_manager.llm_provider_secrets import (
    LLMProviderSecretError,
    SECRET_CIPHERTEXT_PREFIX,
    SETTINGS_CIPHERTEXT_PREFIX,
    encrypt_text,
    decrypt_text,
    load_encryption_key,
)


class TestLLMProviderSecrets(unittest.TestCase):
    def test_aes_gcm_roundtrip_and_tamper_detection(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            key = load_encryption_key(tmp_path / "providers.sqlite3")
            ciphertext = encrypt_text("super-secret", key)

            self.assertTrue(ciphertext.startswith(SECRET_CIPHERTEXT_PREFIX))
            self.assertNotIn("super-secret", ciphertext)
            self.assertEqual(decrypt_text(ciphertext, key), "super-secret")

            tampered = ciphertext[:-1] + ("A" if ciphertext[-1] != "A" else "B")
            with self.assertRaises(LLMProviderSecretError):
                decrypt_text(tampered, key)

    def test_provider_db_stores_api_key_and_sensitive_settings_encrypted(self):
        with tempfile.TemporaryDirectory() as tmp:
            db_path = Path(tmp) / "providers.sqlite3"

            with LLMProviderStore(db_path) as store:
                provider = store.create(
                    LLMProviderCreate(
                        name="Encrypted Provider",
                        base_url="https://api.example.com/v1",
                        api_key="API-SECRET-123",
                        model="model-a",
                        settings={
                            "organization_id": "org-visible",
                            "token": "TOKEN-SECRET-456",
                            "nested": {"password": "PASSWORD-SECRET-789"},
                        },
                    )
                )

                loaded = store.require(provider.provider_id)
                self.assertEqual(loaded.secret_value(), "API-SECRET-123")
                self.assertEqual(loaded.settings["token"], "TOKEN-SECRET-456")
                self.assertEqual(loaded.settings["nested"]["password"], "PASSWORD-SECRET-789")

                public = loaded.to_public_dict()
                self.assertEqual(public["api_key_masked"], "••••••••")
                self.assertEqual(public["settings"]["organization_id"], "org-visible")
                self.assertEqual(public["settings"]["token"], "***configured***")
                self.assertEqual(public["settings"]["nested"]["password"], "***configured***")
                self.assertNotIn("API-SECRET-123", str(public))
                self.assertNotIn("TOKEN-SECRET-456", str(public))
                self.assertNotIn("PASSWORD-SECRET-789", str(public))

            with sqlite3.connect(db_path) as conn:
                row = conn.execute(
                    "SELECT api_key, settings_json FROM llm_providers WHERE provider_id = ?",
                    (provider.provider_id,),
                ).fetchone()

            self.assertIsNotNone(row)
            stored_api_key, settings_json = row
            self.assertTrue(stored_api_key.startswith(SECRET_CIPHERTEXT_PREFIX))
            self.assertNotEqual(stored_api_key, "API-SECRET-123")
            self.assertNotIn("API-SECRET-123", stored_api_key)
            self.assertIn(SETTINGS_CIPHERTEXT_PREFIX, settings_json)
            self.assertNotIn("TOKEN-SECRET-456", settings_json)
            self.assertNotIn("PASSWORD-SECRET-789", settings_json)

    def test_legacy_plaintext_provider_is_migrated_on_open(self):
        with tempfile.TemporaryDirectory() as tmp:
            db_path = Path(tmp) / "legacy.sqlite3"
            with sqlite3.connect(db_path) as conn:
                conn.executescript(
                    """
                    CREATE TABLE llm_providers (
                        provider_id TEXT PRIMARY KEY,
                        name TEXT NOT NULL,
                        provider_type TEXT NOT NULL,
                        base_url TEXT,
                        api_key TEXT,
                        model TEXT,
                        enabled INTEGER NOT NULL,
                        settings_json TEXT NOT NULL,
                        created_at TEXT NOT NULL,
                        updated_at TEXT NOT NULL
                    );
                    CREATE TABLE llm_provider_state (
                        key TEXT PRIMARY KEY,
                        value TEXT NOT NULL
                    );
                    """
                )
                conn.execute(
                    """
                    INSERT INTO llm_providers
                    (provider_id, name, provider_type, base_url, api_key, model, enabled,
                     settings_json, created_at, updated_at)
                    VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                    """,
                    (
                        "legacy-provider",
                        "Legacy",
                        "openai_compatible",
                        "https://example.com/v1",
                        "LEGACY-API-SECRET",
                        "model-a",
                        1,
                        '{"token":"LEGACY-TOKEN-SECRET","safe":"ok"}',
                        "2026-09-22T00:00:00+00:00",
                        "2026-09-22T00:00:00+00:00",
                    ),
                )
                conn.commit()

            with LLMProviderStore(db_path) as store:
                loaded = store.require("legacy-provider")
                self.assertEqual(loaded.secret_value(), "LEGACY-API-SECRET")
                self.assertEqual(loaded.settings["token"], "LEGACY-TOKEN-SECRET")
                self.assertEqual(loaded.settings["safe"], "ok")

            with sqlite3.connect(db_path) as conn:
                api_key, settings_json = conn.execute(
                    "SELECT api_key, settings_json FROM llm_providers WHERE provider_id = ?",
                    ("legacy-provider",),
                ).fetchone()

            self.assertTrue(api_key.startswith(SECRET_CIPHERTEXT_PREFIX))
            self.assertNotIn("LEGACY-API-SECRET", api_key)
            self.assertIn(SETTINGS_CIPHERTEXT_PREFIX, settings_json)
            self.assertNotIn("LEGACY-TOKEN-SECRET", settings_json)

    def test_env_encryption_key_is_recoverable_and_db_has_no_plaintext(self):
        with tempfile.TemporaryDirectory() as tmp:
            db_path = Path(tmp) / "env-key.sqlite3"
            with patch.dict(os.environ, {"LLM_PROVIDER_ENCRYPTION_KEY": "local-development-master-secret"}):
                with LLMProviderStore(db_path) as store:
                    provider = store.create(
                        LLMProviderCreate(
                            name="Env Key",
                            base_url="https://example.com/v1",
                            api_key="ENV-SECRET",
                            model="model-a",
                        )
                    )
                    self.assertEqual(store.require(provider.provider_id).secret_value(), "ENV-SECRET")

            with patch.dict(os.environ, {"LLM_PROVIDER_ENCRYPTION_KEY": "different-master-secret"}):
                with LLMProviderStore(db_path) as store:
                    with self.assertRaises(LLMProviderSecretError):
                        store.require(provider.provider_id)

    @unittest.skipIf(os.name == "nt", "symlink semantics differ on Windows")
    def test_key_file_symlink_is_rejected(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            key_path = tmp_path / ".llm_provider_secret.key"
            target = tmp_path / "target.key"
            target.write_bytes(b"x" * 32)
            key_path.symlink_to(target)

            with self.assertRaises(LLMProviderSecretError):
                load_encryption_key(tmp_path / "providers.sqlite3")


if __name__ == "__main__":
    unittest.main()
