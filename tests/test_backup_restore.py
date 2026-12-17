"""Unit tests for Homelab Backup & Restore CLI (Track 3)."""

from __future__ import annotations

import io
import json
import os
from pathlib import Path
import sqlite3
import stat
import tarfile
import tempfile
import unittest

from scripts.backup_restore import (
    BackupRestoreError,
    create_backup,
    restore_backup,
    verify_backup,
)


class TestBackupRestore(unittest.TestCase):
    def test_full_roundtrip_backup_verify_and_restore(self):
        with tempfile.TemporaryDirectory() as src_tmp, tempfile.TemporaryDirectory() as dst_tmp:
            src = Path(src_tmp)
            dst = Path(dst_tmp)

            # Seed conf.yaml, encryption key, resource modules, SQLite WAL DB, chat history, and Brain knowledge DB
            (src / "conf.yaml").write_text("system_config:\n  api_key: olv_test123\n", encoding="utf-8")
            (src / ".llm_provider_secret.key").write_bytes(b"K" * 32)
            (src / "data").mkdir(parents=True, exist_ok=True)
            (src / "data" / "resource_modules.json").write_text('{"enabled":{"ocr":false}}', encoding="utf-8")

            conn = sqlite3.connect(src / ".llm_providers.sqlite3")
            conn.execute("PRAGMA journal_mode=WAL")
            conn.execute("CREATE TABLE providers (id TEXT PRIMARY KEY, name TEXT)")
            conn.execute("INSERT INTO providers VALUES ('p1', 'Local Ollama')")
            conn.commit()

            (src / "generated_files").mkdir()
            kconn = sqlite3.connect(src / "generated_files" / ".assistant_knowledge.sqlite3")
            kconn.execute("CREATE TABLE memories (id TEXT PRIMARY KEY, fact TEXT)")
            kconn.execute("INSERT INTO memories VALUES ('m1', 'User loves sunflowers')")
            kconn.commit()
            kconn.close()

            (src / "chat_history" / "hana_01").mkdir(parents=True)
            (src / "chat_history" / "hana_01" / "hist.json").write_text('[{"role":"user","content":"hi"}]')

            # Backup WHILE src SQLite connection is still open in WAL mode!
            out_archive = src / "backups" / "test_snap.tar.gz"
            res = create_backup(src, out_archive)
            conn.close()

            self.assertTrue(out_archive.is_file())
            self.assertGreaterEqual(res["file_count"], 5)
            if os.name == "posix":
                mode = stat.S_IMODE(out_archive.stat().st_mode)
                self.assertEqual(mode, 0o600)

            ver = verify_backup(out_archive)
            self.assertTrue(ver["ok"])

            restored = restore_backup(out_archive, dst)
            self.assertTrue(restored["ok"])
            self.assertIn("olv_test123", (dst / "conf.yaml").read_text(encoding="utf-8"))
            self.assertEqual((dst / ".llm_provider_secret.key").read_bytes(), b"K" * 32)
            self.assertIn('"ocr":false', (dst / "data" / "resource_modules.json").read_text(encoding="utf-8"))
            if os.name == "posix":
                self.assertEqual(stat.S_IMODE((dst / ".llm_provider_secret.key").stat().st_mode), 0o600)

            rconn = sqlite3.connect(dst / ".llm_providers.sqlite3")
            row = rconn.execute("SELECT name FROM providers WHERE id='p1'").fetchone()
            rconn.close()
            self.assertEqual(row[0], "Local Ollama")

            rkconn = sqlite3.connect(dst / "generated_files" / ".assistant_knowledge.sqlite3")
            mrow = rkconn.execute("SELECT fact FROM memories WHERE id='m1'").fetchone()
            rkconn.close()
            self.assertEqual(mrow[0], "User loves sunflowers")

            # Refuses to overwrite existing state without --force
            with self.assertRaises(BackupRestoreError):
                restore_backup(out_archive, dst, force=False)

    def test_rejects_tar_slip_and_symlinks_and_tampered_checksum(self):
        with tempfile.TemporaryDirectory() as tmp:
            tdir = Path(tmp)

            # 1. Tar-slip path traversal
            bad_tar = tdir / "traversal.tar.gz"
            with tarfile.open(bad_tar, "w:gz") as tf:
                payload = b"pwn"
                info = tarfile.TarInfo(name="../evil.txt")
                info.size = len(payload)
                tf.addfile(info, io.BytesIO(payload))
            with self.assertRaises(BackupRestoreError):
                verify_backup(bad_tar)

            # 2. Symlink member
            sym_tar = tdir / "symlink.tar.gz"
            with tarfile.open(sym_tar, "w:gz") as tf:
                info = tarfile.TarInfo(name="conf.yaml")
                info.type = tarfile.SYMTYPE
                info.linkname = "/etc/passwd"
                tf.addfile(info)
            with self.assertRaises(BackupRestoreError):
                verify_backup(sym_tar)

            # 3. Checksum mismatch tampering
            tamper_tar = tdir / "tampered.tar.gz"
            with tarfile.open(tamper_tar, "w:gz") as tf:
                body = b"tampered_content"
                bi = tarfile.TarInfo(name="conf.yaml")
                bi.size = len(body)
                tf.addfile(bi, io.BytesIO(body))
                manifest = json.dumps(
                    {
                        "format": "open-anime-assistant-backup",
                        "version": 1,
                        "created_at": "2026-12-17T00:00:00Z",
                        "file_count": 1,
                        "files": {
                            "conf.yaml": {"sha256": "0" * 64, "size": len(body), "sensitive": True}
                        },
                    }
                ).encode()
                mi = tarfile.TarInfo(name="manifest.json")
                mi.size = len(manifest)
                tf.addfile(mi, io.BytesIO(manifest))
            with self.assertRaises(BackupRestoreError):
                verify_backup(tamper_tar)


if __name__ == "__main__":
    unittest.main()

