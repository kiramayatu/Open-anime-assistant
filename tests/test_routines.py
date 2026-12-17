"""Unit & API tests for Scheduled Daily Routines & Briefings."""

from __future__ import annotations

import asyncio
from datetime import datetime
import os
from pathlib import Path
import stat
import tempfile
from types import SimpleNamespace
import unittest

from fastapi import FastAPI
from fastapi.testclient import TestClient

from src.open_assistant.routine_routes import init_routine_routes
from src.open_assistant.routines import (
    Routine,
    RoutineCreate,
    RoutineScheduler,
    RoutineStore,
    is_routine_due,
    matches_cron,
    run_routine,
)


class _FakeLLM:
    def __init__(self, reply: str):
        self.reply = reply
        self.calls: list[dict] = []

    async def chat_completion(self, messages, system=""):
        self.calls.append({"messages": messages, "system": system})
        yield self.reply


class _FakeWsHandler:
    def __init__(self):
        self.delivered: list[dict] = []

    async def trigger_proactive_reminder(self, message: str, *, source: str, mode: str):
        self.delivered.append({"message": message, "source": source, "mode": mode})
        return {"delivered": True}


class TestScheduledRoutines(unittest.TestCase):
    def test_schedule_matching_and_per_minute_dedup(self):
        mon_8am = datetime(2026, 12, 14, 8, 0)  # Monday
        sat_8am = datetime(2026, 12, 19, 8, 0)  # Saturday

        r_week = Routine(
            id="r1", name="Morning", enabled=True, schedule_type="weekdays", time_hhmm="08:00", prompt="Hi"
        )
        self.assertTrue(is_routine_due(r_week, mon_8am))
        self.assertFalse(is_routine_due(r_week, sat_8am))

        # Already fired this minute -> not due again
        r_week.last_run_minute_key = "2026-12-14 08:00"
        self.assertFalse(is_routine_due(r_week, mon_8am))

        # Disabled -> never due
        r_week.enabled = False
        r_week.last_run_minute_key = ""
        self.assertFalse(is_routine_due(r_week, mon_8am))

        # Cron 5-field matching
        self.assertTrue(matches_cron("0 8 * * 1-5", mon_8am))
        self.assertFalse(matches_cron("0 8 * * 1-5", sat_8am))
        self.assertTrue(matches_cron("*/15 8 * * *", mon_8am))

    def test_store_crud_permissions_and_api_run_now(self):
        with tempfile.TemporaryDirectory() as tmp:
            store_path = Path(tmp) / ".routines.json"
            store = RoutineStore(store_path)

            # Seeds 2 default templates (disabled)
            defaults = store.list()
            self.assertEqual(len(defaults), 2)
            self.assertTrue(all(not r.enabled for r in defaults))

            llm = _FakeLLM("Good morning! You have a clear schedule today—let's make it count.")
            ws = _FakeWsHandler()
            ctx = SimpleNamespace(
                system_config=SimpleNamespace(api_key="routine-secret"),
                agent_engine=SimpleNamespace(_llm=llm),
                _session_contexts=[],
            )
            app = FastAPI()
            app.include_router(init_routine_routes(ctx, ws_handler=ws, store=store))
            client = TestClient(app)
            headers = {"Authorization": "Bearer routine-secret"}

            # Unauthorized rejected
            self.assertEqual(client.get("/api/routines").status_code, 401)

            # Create routine
            r_c = client.post(
                "/api/routines",
                headers=headers,
                json={
                    "name": "Hydration Check",
                    "enabled": True,
                    "schedule_type": "daily",
                    "time_hhmm": "15:00",
                    "prompt": "Remind me to drink water.",
                },
            )
            self.assertEqual(r_c.status_code, 200)
            rid = r_c.json()["routine"]["id"]
            if os.name == "posix":
                self.assertEqual(stat.S_IMODE(store_path.stat().st_mode), 0o600)

            # Reject invalid cron expression
            self.assertEqual(
                client.post(
                    "/api/routines",
                    headers=headers,
                    json={
                        "name": "Bad Cron",
                        "schedule_type": "cron",
                        "cron_expr": "invalid cron",
                        "prompt": "hi",
                    },
                ).status_code,
                422,
            )

            # Run now delivers spoken briefing + uses <untrusted_routine_context> framing
            r_run = client.post(f"/api/routines/{rid}/run-now", headers=headers)
            self.assertEqual(r_run.status_code, 200)
            self.assertIn("Good morning!", r_run.json()["output"])
            self.assertEqual(len(ws.delivered), 1)
            self.assertIn("<untrusted_routine_context>", llm.calls[-1]["messages"][0]["content"])

            # Scheduler tick_once fires due routine once and deduplicates second tick in same minute
            sched = RoutineScheduler(default_context_cache=ctx, ws_handler=ws, store=store)
            t15 = datetime(2026, 12, 17, 15, 0)
            res1 = asyncio.run(sched.tick_once(now=t15))
            res2 = asyncio.run(sched.tick_once(now=t15))
            self.assertEqual(len(res1), 1)
            self.assertEqual(len(res2), 0)

            # Delete routine
            self.assertEqual(client.delete(f"/api/routines/{rid}", headers=headers).status_code, 200)


if __name__ == "__main__":
    unittest.main()

