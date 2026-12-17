"""Unit & API tests for Visual Memory & Brain Inspector (grouping, duplicate merge, provenance)."""

from __future__ import annotations

from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from fastapi import FastAPI
from fastapi.testclient import TestClient

from src.open_assistant.artifacts.manager import ArtifactManager
from src.open_assistant.artifacts.memory_store import PersonalMemoryStore
from src.open_assistant.artifacts.workspace import WorkspaceManager
from src.open_assistant.routes import init_artifact_download_routes


class TestBrainInspector(unittest.TestCase):
    def test_category_summary_duplicate_detection_and_atomic_merge(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "generated_files"
            root.mkdir(parents=True, exist_ok=True)
            with PersonalMemoryStore(root) as mstore:
                m1, _ = mstore.add_memory("User uses an RTX 5060 Ti 16GB GPU for local LLMs", category="profile", pinned=True)
                m2, _ = mstore.add_memory("User runs local LLMs on an RTX 5060 Ti 16GB GPU", category="profile")
                m3, _ = mstore.add_memory("User prefers dark mode and iced matcha latte", category="preference")

                summary = mstore.list_memories_summary()
                self.assertEqual(summary["total"], 3)
                self.assertEqual(summary["counts_by_category"][m1.category], 2)
                self.assertEqual(summary["counts_by_category"][m3.category], 1)

                filtered = mstore.list_memories_summary(category="preference", query="matcha")
                self.assertEqual(len(filtered["memories"]), 1)
                self.assertEqual(filtered["memories"][0]["memory_id"], m3.memory_id)

                # Duplicate detection finds m1 & m2 without mutating store
                groups = mstore.find_duplicate_groups(similarity_threshold=0.5)
                self.assertEqual(len(groups), 1)
                self.assertEqual(groups[0]["suggested_keep_id"], m1.memory_id)
                self.assertEqual(len(mstore.list_memories()), 3)

                # Merge keeps m1 (preserving pinned=True) and removes m2
                merged = mstore.merge_memories(
                    m1.memory_id,
                    [m2.memory_id],
                    "User runs local LLMs on RTX 5060 Ti 16GB + RTX 3060 12GB",
                )
                self.assertTrue(merged["ok"])
                self.assertEqual(merged["removed_count"], 1)
                self.assertTrue(merged["memory"]["pinned"])
                self.assertEqual(len(mstore.list_memories()), 2)

                # Recall with provenance items returns exact matched memories
                block, recalled = mstore.build_memory_prompt_block_with_items("What GPU do I use for local LLMs?")
                self.assertIn("<user_memory", block)
                self.assertTrue(any(r.memory_id == m1.memory_id for r in recalled))

    def test_duplicates_and_merge_api_endpoints(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "generated_files"
            root.mkdir(parents=True, exist_ok=True)
            with PersonalMemoryStore(root) as mstore:
                m1, _ = mstore.add_memory("User lives in Jakarta and works on Homelab", category="profile")
                m2, _ = mstore.add_memory("User lives in Jakarta and builds a Homelab server", category="profile")

            ctx = SimpleNamespace(
                system_config=SimpleNamespace(api_key="brain-secret"),
                character_config=SimpleNamespace(character_name="Hana"),
                agent_engine=None,
                _session_contexts=[],
            )
            app = FastAPI()
            app.include_router(init_artifact_download_routes(ctx))
            headers = {"Authorization": "Bearer brain-secret"}

            def _fake_mgrs():
                return WorkspaceManager(root), ArtifactManager(root / "artifacts.sqlite3")

            with patch("src.open_assistant.routes._artifact_managers", side_effect=_fake_mgrs):
                client = TestClient(app)

                self.assertEqual(client.get("/api/brain/memories/duplicates").status_code, 401)
                r_dups = client.get("/api/brain/memories/duplicates?threshold=0.45", headers=headers)
                self.assertEqual(r_dups.status_code, 200)
                self.assertEqual(r_dups.json()["count"], 1)

                r_merge = client.post(
                    "/api/brain/memories/merge",
                    headers=headers,
                    json={
                        "keep_id": m1.memory_id,
                        "drop_ids": [m2.memory_id],
                        "merged_content": "User lives in Jakarta and runs a self-hosted Homelab server",
                    },
                )
                self.assertEqual(r_merge.status_code, 200)
                self.assertEqual(r_merge.json()["removed_count"], 1)

                r_dups2 = client.get("/api/brain/memories/duplicates?threshold=0.45", headers=headers)
                self.assertEqual(r_dups2.json()["count"], 0)


if __name__ == "__main__":
    unittest.main()
