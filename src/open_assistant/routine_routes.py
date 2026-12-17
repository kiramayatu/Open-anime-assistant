"""Authenticated REST API for Scheduled Daily Routines & Briefings."""

from __future__ import annotations

import json
import secrets
from typing import Any, Optional

from fastapi import APIRouter, Depends, HTTPException, Request, status
from fastapi.security import HTTPAuthorizationCredentials, HTTPBearer
from pydantic import ValidationError

from .routines import RoutineCreate, RoutineStore, RoutineUpdate, run_routine

_security = HTTPBearer(auto_error=False)
_MAX_BODY_BYTES = 128 * 1024


def _normalize_key(value: str | None) -> str:
    value = (value or "").strip()
    if len(value) >= 2 and value[0] == value[-1] and value[0] in ("'", '"'):
        value = value[1:-1].strip()
    return value


def init_routine_routes(
    default_context_cache: Any,
    ws_handler: Any = None,
    store: Optional[RoutineStore] = None,
) -> APIRouter:
    router = APIRouter()
    routine_store = store or RoutineStore()

    async def verify_api_key(auth: HTTPAuthorizationCredentials = Depends(_security)):
        expected = _normalize_key(getattr(default_context_cache.system_config, "api_key", None))
        if not expected:
            raise HTTPException(
                status_code=status.HTTP_503_SERVICE_UNAVAILABLE,
                detail="Server API key is not configured",
            )
        provided = _normalize_key(auth.credentials if auth else None)
        if not provided or not secrets.compare_digest(provided, expected):
            raise HTTPException(
                status_code=status.HTTP_401_UNAUTHORIZED,
                detail="Invalid or Missing API Key",
                headers={"WWW-Authenticate": "Bearer"},
            )
        return provided

    async def _json_body(request: Request) -> dict:
        chunks: list[bytes] = []
        total = 0
        async for chunk in request.stream():
            total += len(chunk)
            if total > _MAX_BODY_BYTES:
                raise HTTPException(status_code=413, detail="Request payload too large.")
            chunks.append(chunk)
        raw = b"".join(chunks)
        if not raw.strip():
            return {}
        try:
            parsed = json.loads(raw.decode("utf-8"))
        except Exception as exc:
            raise HTTPException(status_code=400, detail="Invalid JSON body") from exc
        if not isinstance(parsed, dict):
            raise HTTPException(status_code=422, detail="JSON body must be an object")
        return parsed

    @router.get("/api/routines", dependencies=[Depends(verify_api_key)])
    async def list_routines():
        return {"routines": [r.model_dump(mode="json") for r in routine_store.list()]}

    @router.post("/api/routines", dependencies=[Depends(verify_api_key)])
    async def create_routine(request: Request):
        body = await _json_body(request)
        try:
            payload = RoutineCreate.model_validate(body)
            created = routine_store.create(payload)
        except (ValidationError, ValueError) as exc:
            raise HTTPException(status_code=422, detail=str(exc)) from exc
        return {"ok": True, "routine": created.model_dump(mode="json")}

    @router.put("/api/routines/{routine_id}", dependencies=[Depends(verify_api_key)])
    async def update_routine(routine_id: str, request: Request):
        body = await _json_body(request)
        try:
            payload = RoutineUpdate.model_validate(body)
            updated = routine_store.update(routine_id, payload)
        except KeyError:
            raise HTTPException(status_code=404, detail="Routine not found.")
        except (ValidationError, ValueError) as exc:
            raise HTTPException(status_code=422, detail=str(exc)) from exc
        return {"ok": True, "routine": updated.model_dump(mode="json")}

    @router.delete("/api/routines/{routine_id}", dependencies=[Depends(verify_api_key)])
    async def delete_routine(routine_id: str):
        if not routine_store.delete(routine_id):
            raise HTTPException(status_code=404, detail="Routine not found.")
        return {"ok": True}

    @router.post("/api/routines/{routine_id}/run-now", dependencies=[Depends(verify_api_key)])
    async def run_routine_now(routine_id: str):
        routine = routine_store.get(routine_id)
        if routine is None:
            raise HTTPException(status_code=404, detail="Routine not found.")
        res = await run_routine(
            routine,
            default_context_cache=default_context_cache,
            ws_handler=ws_handler,
            store=routine_store,
        )
        if not res.get("ok"):
            raise HTTPException(status_code=503, detail=res.get("error") or "Routine failed.")
        return res

    return router

