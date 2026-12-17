"""Authenticated REST API for the Manga Translation Studio (edit / verify / re-render translated pages)."""

from __future__ import annotations

import asyncio
import base64
import binascii
import io
import json
import math
from pathlib import Path
import re
import secrets
from typing import Any, Optional
import zipfile

from fastapi import APIRouter, Depends, HTTPException, Request, status
from fastapi.responses import Response
from fastapi.security import HTTPAuthorizationCredentials, HTTPBearer
from loguru import logger
from pydantic import ValidationError

from .agent.document_ocr import (
    OCRBox,
    ocr_single_manga_crop,
    render_translated_manga_image,
    retranslate_manga_bubbles_with_feedback,
    romanize_manga_bubbles_with_llm,
    translate_ocr_boxes_with_llm,
    verify_manga_translations_with_llm,
)
from .artifacts.manga_fonts import MAX_FONT_BYTES, list_fonts, save_custom_font
from .artifacts.manga_project import (
    BubbleStyle,
    MangaBubble,
    MangaProject,
    MangaProjectStore,
    build_project,
    parse_transcript_pairs,
    project_render_inputs,
)
from .artifacts.manga_series import SeriesStore, StylePresetStore, merged_glossary
from .artifacts.skills import AssistantKnowledgeStore

_security = HTTPBearer(auto_error=False)
_LOOPBACK = {"127.0.0.1", "::1", "localhost"}
_ID_RE = re.compile(r"^[A-Za-z0-9_-]{1,64}$")
_LANG_RE = re.compile(r"^[A-Za-z0-9 _()-]{1,40}$")
_MAX_JSON_BODY_BYTES = 1024 * 1024  # 1 MiB for metadata/project payloads
_MAX_FONT_UPLOAD_BODY_BYTES = 22 * 1024 * 1024  # 22 MiB for base64-encoded 15 MB font


def _normalize_key(value: str | None) -> str:
    value = (value or "").strip()
    if len(value) >= 2 and value[0] == value[-1] and value[0] in ("'", '"'):
        value = value[1:-1].strip()
    return value


def init_manga_routes(default_context_cache: Any) -> APIRouter:
    router = APIRouter()

    async def verify_api_key(auth: HTTPAuthorizationCredentials = Depends(_security)):
        expected = _normalize_key(getattr(default_context_cache.system_config, "api_key", None))
        if not expected:
            raise HTTPException(status_code=status.HTTP_503_SERVICE_UNAVAILABLE, detail="Server API key is not configured")
        provided = _normalize_key(auth.credentials if auth else None)
        if not provided or not secrets.compare_digest(provided, expected):
            raise HTTPException(
                status_code=status.HTTP_401_UNAUTHORIZED,
                detail="Invalid or Missing API Key",
                headers={"WWW-Authenticate": "Bearer"},
            )
        return provided

    def _managers():
        from .routes import _artifact_managers

        return _artifact_managers()

    async def _json_body(request: Request, *, max_bytes: int = _MAX_JSON_BODY_BYTES) -> dict:
        cl = request.headers.get("content-length")
        if cl:
            try:
                if int(cl) > max_bytes:
                    raise HTTPException(status_code=413, detail="Request payload exceeds size limit.")
            except ValueError:
                pass
        chunks: list[bytes] = []
        total = 0
        async for chunk in request.stream():
            total += len(chunk)
            if total > max_bytes:
                raise HTTPException(status_code=413, detail="Request payload exceeds size limit.")
            chunks.append(chunk)
        raw = b"".join(chunks)
        if not raw.strip():
            return {}
        try:
            parsed = json.loads(raw.decode("utf-8"))
        except Exception as exc:
            raise HTTPException(status_code=400, detail="Invalid JSON request body") from exc
        if not isinstance(parsed, dict):
            raise HTTPException(status_code=422, detail="JSON body must be an object")
        return parsed

    def _main_llm() -> Any:
        llm = getattr(getattr(default_context_cache, "agent_engine", None), "_llm", None)
        for sess in list(getattr(default_context_cache, "_session_contexts", []) or []):
            sess_llm = getattr(getattr(sess, "agent_engine", None), "_llm", None)
            if sess_llm is not None:
                return sess_llm
        return llm

    def _reviewer_or_main_llm() -> Any:
        reviewer = getattr(default_context_cache, "reviewer_llm", None)
        return reviewer if reviewer is not None else _main_llm()

    def _read_artifact_bytes(workspace_manager, artifact_manager, artifact_id: str, workspace_id: str) -> tuple[Any, bytes]:
        try:
            art = artifact_manager.require(artifact_id)
        except KeyError:
            raise HTTPException(status_code=404, detail="Page image is missing from the workspace.")
        if art.workspace_id != workspace_id or not art.path:
            raise HTTPException(status_code=404, detail="Page image is missing from the workspace.")
        path = workspace_manager._resolve_file(workspace_id, art.path)
        if path.is_symlink() or not path.is_file():
            raise HTTPException(status_code=404, detail="Page image is missing from the workspace.")
        return art, path.read_bytes()

    def _bootstrap_legacy_project(workspace_manager, artifact_manager, kstore, store: MangaProjectStore, artifact_id: str):
        art = artifact_manager.get(artifact_id)
        meta = (getattr(art, "metadata", None) or {}) if art else {}
        source_id = str(meta.get("source_artifact_id") or "")
        if not art or not art.workspace_id or not str(meta.get("source", "")).startswith("manga_translation") or not source_id:
            return None
        src_art = artifact_manager.get(source_id)
        if not src_art or not src_art.path:
            return None
        rec = kstore.get_document_record(source_id)
        raw_boxes = (rec or {}).get("boxes") or []
        if not raw_boxes:
            return None
        boxes: list[OCRBox] = []
        for rb in raw_boxes:
            if isinstance(rb, dict):
                boxes.append(OCRBox(bbox=tuple(int(n) for n in rb["bbox"]), text=str(rb.get("text", "")), confidence=float(rb.get("confidence", 1.0))))  # type: ignore[arg-type]
            else:
                boxes.append(rb)
        _, img_bytes = _read_artifact_bytes(workspace_manager, artifact_manager, source_id, art.workspace_id)
        pairs: list[tuple[str, str]] = []
        stem = Path(art.name).stem
        stem = stem[: -len("_translated")] if stem.endswith("_translated") else stem
        for cand in artifact_manager.list(workspace_id=art.workspace_id):
            if cand.name == f"{stem}_transcript.md" and cand.path:
                try:
                    p = workspace_manager._resolve_file(art.workspace_id, cand.path)
                    pairs = parse_transcript_pairs(p.read_text(encoding="utf-8", errors="replace"))
                except Exception:
                    pairs = []
                break
        translations = [pairs[i][0] if len(pairs) == len(boxes) else boxes[i].text for i in range(len(boxes))]
        project = build_project(
            workspace_id=art.workspace_id,
            source_artifact_id=source_id,
            translated_artifact_id=artifact_id,
            source_filename=src_art.name,
            translated_filename=art.name,
            target_language="English",
            image_bytes=img_bytes,
            boxes=boxes,
            translations=translations,
        )
        return store.save(project)

    def _merge_body(project: MangaProject, body: dict) -> MangaProject:
        data = project.model_dump()
        if isinstance(body.get("bubbles"), list):
            data["bubbles"] = body["bubbles"]
        if isinstance(body.get("glossary"), dict):
            data["glossary"] = body["glossary"]
        if isinstance(body.get("target_language"), str):
            data["target_language"] = body["target_language"]
        if isinstance(body.get("series_id"), str):
            data["series_id"] = body["series_id"]
        if isinstance(body.get("chapter_label"), str):
            data["chapter_label"] = body["chapter_label"]
        if isinstance(body.get("page_order"), int) and not isinstance(body.get("page_order"), bool):
            data["page_order"] = body["page_order"]
        try:
            return MangaProject.model_validate(data)
        except ValidationError as exc:
            first = exc.errors()[0] if exc.errors() else {}
            raise HTTPException(status_code=422, detail=f"Invalid project data: {first.get('msg', 'validation error')}") from exc

    def _open_project(artifact_id: str):
        """Return (project, workspace_manager, artifact_manager, store); caller must close managers."""
        if not _ID_RE.match(str(artifact_id or "")):
            raise HTTPException(status_code=404, detail="No manga translation project found for this image.")
        workspace_manager, artifact_manager = _managers()
        try:
            store = MangaProjectStore(workspace_manager.root_dir)
            project = store.find(artifact_id)
            if project is None:
                with AssistantKnowledgeStore(workspace_manager.root_dir) as kstore:
                    project = _bootstrap_legacy_project(workspace_manager, artifact_manager, kstore, store, artifact_id)
            if project is None:
                raise HTTPException(status_code=404, detail="No manga translation project found for this image.")
            return project, workspace_manager, artifact_manager, store
        except Exception:
            artifact_manager.close()
            workspace_manager.close()
            raise

    def _summary(p: MangaProject) -> dict:
        return {
            "project_id": p.project_id,
            "workspace_id": p.workspace_id,
            "translated_artifact_id": p.translated_artifact_id,
            "source_artifact_id": p.source_artifact_id,
            "source_filename": p.source_filename,
            "translated_filename": p.translated_filename,
            "target_language": p.target_language,
            "series_id": p.series_id,
            "chapter_label": p.chapter_label,
            "page_order": p.page_order,
            "bubble_count": len(p.bubbles),
            "updated_at": p.updated_at,
        }

    def _effective_glossary(root_dir: Path, project: MangaProject) -> dict[str, str]:
        series = SeriesStore(root_dir).get(project.series_id) if project.series_id else None
        return merged_glossary(series, project.glossary)

    # ------------------------------------------------------------------ fonts
    @router.get("/api/manga/fonts", dependencies=[Depends(verify_api_key)])
    async def manga_fonts():
        return {"fonts": list_fonts(), "max_upload_bytes": MAX_FONT_BYTES}

    @router.post("/api/manga/fonts/upload", dependencies=[Depends(verify_api_key)])
    async def manga_font_upload(request: Request):
        host = (request.client.host if request.client else "") or ""
        if host not in _LOOPBACK:
            raise HTTPException(status_code=403, detail="Custom font upload is restricted to localhost.")
        body = await _json_body(request, max_bytes=_MAX_FONT_UPLOAD_BODY_BYTES)
        b64 = str(body.get("data_base64") or "")
        if len(b64) > int(MAX_FONT_BYTES * 1.4):
            raise HTTPException(status_code=413, detail="Font exceeds the 15 MB limit.")
        try:
            data = base64.b64decode(b64, validate=True)
            font = save_custom_font(str(body.get("filename") or ""), data)
        except (binascii.Error, ValueError) as exc:
            raise HTTPException(status_code=422, detail=str(exc)) from exc
        return {"ok": True, "font": font, "fonts": list_fonts()}

    # --------------------------------------------------------- series & presets
    @router.get("/api/manga/series", dependencies=[Depends(verify_api_key)])
    async def manga_series_list():
        wm, am = _managers()
        try:
            items = SeriesStore(wm.root_dir).list()
            return {"series": [s.model_dump(mode="json") for s in items]}
        finally:
            am.close()
            wm.close()

    @router.post("/api/manga/series", dependencies=[Depends(verify_api_key)])
    async def manga_series_create(request: Request):
        body = await _json_body(request)
        wm, am = _managers()
        try:
            try:
                created = SeriesStore(wm.root_dir).create(
                    name=str(body.get("name") or ""),
                    glossary=body.get("glossary") if isinstance(body.get("glossary"), dict) else {},
                    default_target_language=str(body.get("default_target_language") or "English"),
                )
            except (ValueError, ValidationError) as exc:
                raise HTTPException(status_code=422, detail=str(exc)) from exc
            return {"ok": True, "series": created.model_dump(mode="json")}
        finally:
            am.close()
            wm.close()

    @router.put("/api/manga/series/{series_id}", dependencies=[Depends(verify_api_key)])
    async def manga_series_update(series_id: str, request: Request):
        if not _ID_RE.match(series_id):
            raise HTTPException(status_code=404, detail="Series not found.")
        body = await _json_body(request)
        wm, am = _managers()
        try:
            try:
                updated = SeriesStore(wm.root_dir).update(
                    series_id,
                    name=body.get("name") if isinstance(body.get("name"), str) else None,
                    glossary=body.get("glossary") if isinstance(body.get("glossary"), dict) else None,
                    default_target_language=body.get("default_target_language") if isinstance(body.get("default_target_language"), str) else None,
                )
            except KeyError:
                raise HTTPException(status_code=404, detail="Series not found.")
            except (ValueError, ValidationError) as exc:
                raise HTTPException(status_code=422, detail=str(exc)) from exc
            return {"ok": True, "series": updated.model_dump(mode="json")}
        finally:
            am.close()
            wm.close()

    @router.delete("/api/manga/series/{series_id}", dependencies=[Depends(verify_api_key)])
    async def manga_series_delete(series_id: str):
        if not _ID_RE.match(series_id):
            raise HTTPException(status_code=404, detail="Series not found.")
        wm, am = _managers()
        try:
            if not SeriesStore(wm.root_dir).delete(series_id):
                raise HTTPException(status_code=404, detail="Series not found.")
            return {"ok": True}
        finally:
            am.close()
            wm.close()

    @router.get("/api/manga/style-presets", dependencies=[Depends(verify_api_key)])
    async def manga_style_presets_list():
        wm, am = _managers()
        try:
            items = StylePresetStore(wm.root_dir).list()
            return {"presets": [p.model_dump(mode="json") for p in items]}
        finally:
            am.close()
            wm.close()

    @router.post("/api/manga/style-presets", dependencies=[Depends(verify_api_key)])
    async def manga_style_presets_create(request: Request):
        body = await _json_body(request)
        wm, am = _managers()
        try:
            raw_style = body.get("style")
            if not isinstance(raw_style, dict):
                raise HTTPException(status_code=422, detail="style must be an object.")
            try:
                created = StylePresetStore(wm.root_dir).create(
                    name=str(body.get("name") or ""),
                    style=raw_style,
                )
            except (ValueError, ValidationError) as exc:
                raise HTTPException(status_code=422, detail=str(exc)) from exc
            return {"ok": True, "preset": created.model_dump(mode="json")}
        finally:
            am.close()
            wm.close()

    @router.delete("/api/manga/style-presets/{preset_id}", dependencies=[Depends(verify_api_key)])
    async def manga_style_presets_delete(preset_id: str):
        if not _ID_RE.match(preset_id):
            raise HTTPException(status_code=404, detail="Style preset not found.")
        wm, am = _managers()
        try:
            try:
                deleted = StylePresetStore(wm.root_dir).delete(preset_id)
            except ValueError as exc:
                raise HTTPException(status_code=400, detail=str(exc)) from exc
            if not deleted:
                raise HTTPException(status_code=404, detail="Style preset not found.")
            return {"ok": True}
        finally:
            am.close()
            wm.close()

    # --------------------------------------------------------------- projects
    @router.get("/api/manga/projects", dependencies=[Depends(verify_api_key)])
    async def manga_projects():
        workspace_manager, artifact_manager = _managers()
        try:
            store = MangaProjectStore(workspace_manager.root_dir)
            alive = []
            for p in store.list():
                if artifact_manager.get(p.translated_artifact_id) is not None:
                    alive.append(_summary(p))
            return {"projects": alive}
        finally:
            artifact_manager.close()
            workspace_manager.close()

    @router.post("/api/manga/projects/apply-style", dependencies=[Depends(verify_api_key)])
    async def manga_apply_style_chapter(request: Request):
        """Apply a BubbleStyle preset to every bubble across selected chapter pages and re-render in-place."""
        body = await _json_body(request)
        raw_ids = body.get("project_ids")
        raw_style = body.get("style")
        if not isinstance(raw_ids, list) or not raw_ids or len(raw_ids) > 100:
            raise HTTPException(status_code=422, detail="project_ids must be a list of 1-100 project IDs.")
        if not isinstance(raw_style, dict):
            raise HTTPException(status_code=422, detail="style must be an object.")
        try:
            style_obj = BubbleStyle.model_validate(raw_style)
        except ValidationError as exc:
            first = exc.errors()[0] if exc.errors() else {}
            raise HTTPException(status_code=422, detail=f"Invalid style: {first.get('msg', 'validation error')}") from exc

        wm, am = _managers()
        updated_ids: list[str] = []
        try:
            store = MangaProjectStore(wm.root_dir)
            for pid in raw_ids:
                sid = str(pid or "").strip()
                if not _ID_RE.match(sid):
                    continue
                proj = store.find(sid)
                if proj is None:
                    continue
                for b in proj.bubbles:
                    b.style = style_obj.model_copy(deep=True)
                try:
                    _, src_bytes = _read_artifact_bytes(wm, am, proj.source_artifact_id, proj.workspace_id)
                    boxes, translations, configs = project_render_inputs(proj)
                    img_bytes, _ = await asyncio.to_thread(
                        render_translated_manga_image,
                        src_bytes,
                        boxes,
                        translations,
                        bubble_configs=configs,
                        output_format="WEBP",
                    )
                    art = am.require(proj.translated_artifact_id)
                    if art.path:
                        wm.write_bytes(proj.workspace_id, art.path, img_bytes)
                        am.update(art.artifact_id, size=len(img_bytes))
                        store.save(proj)
                        updated_ids.append(proj.translated_artifact_id)
                except Exception as exc:
                    logger.warning(f"apply-style skipped page {sid}: {exc}")
            return {"ok": True, "updated_count": len(updated_ids), "updated_ids": updated_ids}
        finally:
            am.close()
            wm.close()

    @router.post("/api/manga/projects/export-chapter", dependencies=[Depends(verify_api_key)])
    async def manga_export_chapter(request: Request):
        """Export 1-100 translated manga pages as a single .cbz, .zip, or .pdf download."""
        body = await _json_body(request)
        raw_ids = body.get("project_ids")
        fmt = str(body.get("format") or "cbz").strip().lower()
        if fmt not in ("zip", "cbz", "pdf"):
            raise HTTPException(status_code=422, detail="format must be 'zip', 'cbz', or 'pdf'.")
        if not isinstance(raw_ids, list) or not raw_ids or len(raw_ids) > 100:
            raise HTTPException(status_code=422, detail="project_ids must be a list of 1-100 project IDs.")
        raw_name = str(body.get("chapter_name") or "manga_chapter").strip()
        safe_name = re.sub(r"[^A-Za-z0-9._-]+", "_", raw_name).strip("._-")[:60] or "manga_chapter"

        wm, am = _managers()
        try:
            store = MangaProjectStore(wm.root_dir)
            pages: list[tuple[int, str, bytes, str]] = []
            for idx, pid in enumerate(raw_ids, 1):
                sid = str(pid or "").strip()
                if not _ID_RE.match(sid):
                    continue
                proj = store.find(sid)
                if proj is None:
                    continue
                try:
                    art, img_bytes = _read_artifact_bytes(wm, am, proj.translated_artifact_id, proj.workspace_id)
                except HTTPException:
                    continue
                lines = [f"## Page {idx}: {proj.source_filename or art.name}", ""]
                for b_idx, b in enumerate([x for x in proj.bubbles if x.enabled], 1):
                    lines.append(f"{b_idx}. **{b.translation}**  \n   _Original:_ {b.ocr_text}")
                pages.append((proj.page_order or idx, art.name, img_bytes, "\n".join(lines)))

            if not pages:
                raise HTTPException(status_code=404, detail="No valid translated pages found to export.")

            if fmt in ("zip", "cbz"):
                buf = io.BytesIO()
                transcript_parts: list[str] = [f"# {safe_name} — Translation Transcript", ""]
                with zipfile.ZipFile(buf, mode="w", compression=zipfile.ZIP_DEFLATED, compresslevel=6) as zf:
                    for seq, (_, fname, img_bytes, md_part) in enumerate(pages, 1):
                        ext = Path(fname).suffix.lower() or ".webp"
                        zf.writestr(f"{seq:03d}_{Path(fname).stem[:40]}{ext}", img_bytes)
                        transcript_parts.append(md_part)
                    if fmt == "zip":
                        zf.writestr("chapter_transcript.md", "\n\n".join(transcript_parts).encode("utf-8"))
                out_bytes = buf.getvalue()
                mime = "application/vnd.comicbook+zip" if fmt == "cbz" else "application/zip"
                return Response(
                    content=out_bytes,
                    media_type=mime,
                    headers={"Content-Disposition": f'attachment; filename="{safe_name}.{fmt}"'},
                )

            def _build_pdf(raw_pages: list[bytes]) -> bytes:
                from PIL import Image

                pil_pages = []
                total_pixels = 0
                try:
                    for raw in raw_pages:
                        with Image.open(io.BytesIO(raw)) as im:
                            px_count = im.size[0] * im.size[1]
                            if px_count > 36_000_000:
                                raise ValueError("Image dimensions exceed maximum supported resolution.")
                            total_pixels += px_count
                            if total_pixels > 180_000_000:
                                raise ValueError("Chapter PDF exceeds maximum total pixel budget (use CBZ/ZIP instead).")
                            pil_pages.append(im.convert("RGB"))
                    pdf_buf = io.BytesIO()
                    pil_pages[0].save(pdf_buf, format="PDF", save_all=True, append_images=pil_pages[1:], resolution=150.0)
                    return pdf_buf.getvalue()
                finally:
                    for im in pil_pages:
                        try:
                            im.close()
                        except Exception:
                            pass

            try:
                pdf_bytes = await asyncio.to_thread(_build_pdf, [p[2] for p in pages])
            except ValueError as exc:
                raise HTTPException(status_code=422, detail=str(exc)) from exc
            return Response(
                content=pdf_bytes,
                media_type="application/pdf",
                headers={"Content-Disposition": f'attachment; filename="{safe_name}.pdf"'},
            )
        finally:
            am.close()
            wm.close()

    @router.get("/api/manga/projects/{artifact_id}", dependencies=[Depends(verify_api_key)])
    async def manga_project_get(artifact_id: str):
        project, wm, am, _ = _open_project(artifact_id)
        try:
            return {"project": project.model_dump(mode="json")}
        finally:
            am.close()
            wm.close()

    @router.post("/api/manga/projects/{artifact_id}/ocr-box", dependencies=[Depends(verify_api_key)])
    async def manga_ocr_box(artifact_id: str, request: Request):
        body = await _json_body(request)
        bbox = body.get("bbox")
        if (
            not isinstance(bbox, list)
            or len(bbox) != 4
            or not all(
                isinstance(n, (int, float))
                and not isinstance(n, bool)
                and math.isfinite(float(n))
                and 0 <= float(n) <= 100_000
                for n in bbox
            )
        ):
            raise HTTPException(status_code=422, detail="bbox must be four finite coordinates [x1, y1, x2, y2] in [0, 100000]")
        raw_lang = body.get("target_language")
        if raw_lang is not None:
            lang_check = str(raw_lang).strip()
            if not _LANG_RE.fullmatch(lang_check):
                raise HTTPException(status_code=422, detail="Invalid target_language value")
        project, wm, am, _ = _open_project(artifact_id)
        try:
            _, img_bytes = _read_artifact_bytes(wm, am, project.source_artifact_id, project.workspace_id)
        finally:
            am.close()
            wm.close()
        x1, y1, x2, y2 = (int(n) for n in bbox)
        if x2 - x1 < 6 or y2 - y1 < 6:
            raise HTTPException(status_code=422, detail="Box is too small.")
        try:
            text, conf = await asyncio.to_thread(ocr_single_manga_crop, img_bytes, [x1, y1, x2, y2])
        except ValueError as exc:
            raise HTTPException(status_code=422, detail=str(exc)) from exc
        translation = ""
        if text and bool(body.get("translate", True)):
            llm = _main_llm()
            target = str(raw_lang).strip() if raw_lang is not None else project.target_language
            try:
                res = await translate_ocr_boxes_with_llm([OCRBox(bbox=(x1, y1, x2, y2), text=text, confidence=conf)], target, llm)
                translation = (res[0] if res else "") or ""
            except Exception as exc:
                logger.warning(f"Manga ocr-box translation failed: {exc}")
        return {"ok": True, "ocr_text": text, "confidence": conf, "translation": translation if translation != text else ""}

    @router.post("/api/manga/projects/{artifact_id}/retranslate", dependencies=[Depends(verify_api_key)])
    async def manga_retranslate(artifact_id: str, request: Request):
        body = await _json_body(request)
        project, wm, am, _ = _open_project(artifact_id)
        root_dir = wm.root_dir
        am.close()
        wm.close()
        project = _merge_body(project, body)
        ids = body.get("bubble_ids")
        enabled = [b for b in project.bubbles]
        if isinstance(ids, list) and ids:
            wanted = {str(i) for i in ids}
            targets = [i for i, b in enumerate(enabled) if b.id in wanted]
        else:
            targets = [i for i, b in enumerate(enabled) if b.enabled]
        if not targets:
            raise HTTPException(status_code=422, detail="No matching bubbles to re-translate.")
        llm = _main_llm()
        if llm is None:
            raise HTTPException(status_code=503, detail="No LLM engine initialized")
        result = await retranslate_manga_bubbles_with_feedback(
            [{"ocr_text": b.ocr_text, "translation": b.translation} for b in enabled],
            targets,
            project.target_language,
            llm,
            feedback=str(body.get("feedback") or ""),
            glossary=_effective_glossary(root_dir, project),
        )
        if not result:
            raise HTTPException(status_code=502, detail="The LLM did not return a usable translation.")
        return {
            "ok": True,
            "translations": {enabled[i].id: text for i, text in result.items()},
        }

    @router.post("/api/manga/projects/{artifact_id}/romanize", dependencies=[Depends(verify_api_key)])
    async def manga_romanize(artifact_id: str, request: Request):
        body = await _json_body(request)
        project, wm, am, store = _open_project(artifact_id)
        try:
            project = _merge_body(project, body)
            ids = body.get("bubble_ids")
            if isinstance(ids, list) and ids:
                wanted = {str(i) for i in ids}
                targets = [i for i, b in enumerate(project.bubbles) if b.id in wanted]
            else:
                targets = [i for i, b in enumerate(project.bubbles) if b.ocr_text.strip()]
            if not targets:
                return {"ok": True, "romanizations": {}}
            llm = _main_llm()
            if llm is None:
                raise HTTPException(status_code=503, detail="No LLM engine initialized")
            result = await romanize_manga_bubbles_with_llm(
                [{"ocr_text": b.ocr_text} for b in project.bubbles],
                targets,
                llm,
            )
            romanizations: dict[str, str] = {}
            for i, text in result.items():
                project.bubbles[i].romanization = text
                romanizations[project.bubbles[i].id] = text
            if romanizations and not body.get("bubbles"):
                store.save(project)
            return {"ok": True, "romanizations": romanizations}
        finally:
            am.close()
            wm.close()

    @router.post("/api/manga/projects/{artifact_id}/verify", dependencies=[Depends(verify_api_key)])
    async def manga_verify(artifact_id: str, request: Request):
        body = await _json_body(request)
        project, wm, am, _ = _open_project(artifact_id)
        root_dir = wm.root_dir
        am.close()
        wm.close()
        project = _merge_body(project, body)
        active = [b for b in project.bubbles if b.enabled]
        llm = _reviewer_or_main_llm()
        if llm is None:
            raise HTTPException(status_code=503, detail="No LLM engine initialized")
        results = await verify_manga_translations_with_llm(
            [{"ocr_text": b.ocr_text, "translation": b.translation} for b in active],
            project.target_language,
            llm,
            glossary=_effective_glossary(root_dir, project),
        )
        if not results:
            raise HTTPException(status_code=502, detail="The reviewer did not return a usable verdict.")
        flags = {}
        for r in results:
            b = active[r["index"]]
            flags[b.id] = {"status": r["status"], "reason": r["reason"], "suggested": r["suggested"]}
        return {
            "ok": True,
            "flags": flags,
            "issue_count": sum(1 for f in flags.values() if f["status"] == "issue"),
            "reviewer": "cloud_reviewer" if getattr(default_context_cache, "reviewer_llm", None) is not None else "main_llm",
        }

    @router.post("/api/manga/projects/{artifact_id}/render", dependencies=[Depends(verify_api_key)])
    async def manga_render(artifact_id: str, request: Request):
        body = await _json_body(request)
        preview = bool(body.get("preview"))
        export_png = bool(body.get("export_png"))
        project, wm, am, store = _open_project(artifact_id)
        try:
            project = _merge_body(project, body)
            _, src_bytes = _read_artifact_bytes(wm, am, project.source_artifact_id, project.workspace_id)
            boxes, translations, configs = project_render_inputs(project)

            fmt = "PNG" if export_png else "WEBP"
            try:
                img_bytes, transcript_md = await asyncio.to_thread(
                    render_translated_manga_image,
                    src_bytes,
                    boxes,
                    translations,
                    bubble_configs=configs,
                    output_format=fmt,
                )
            except ValueError as exc:
                raise HTTPException(status_code=422, detail=str(exc)) from exc
            if preview or export_png:
                return {
                    "ok": True,
                    "preview": preview,
                    "mime_type": "image/png" if export_png else "image/webp",
                    "image_base64": base64.b64encode(img_bytes).decode("ascii"),
                }

            try:
                art = am.require(project.translated_artifact_id)
            except KeyError:
                raise HTTPException(status_code=404, detail="Translated page artifact no longer exists.")
            if not art.path:
                raise HTTPException(status_code=404, detail="Translated page artifact has no file.")
            wm.write_bytes(project.workspace_id, art.path, img_bytes)
            am.update(art.artifact_id, size=len(img_bytes))

            stem = Path(art.name).stem
            stem = stem[: -len("_translated")] if stem.endswith("_translated") else stem
            for cand in am.list(workspace_id=project.workspace_id):
                if cand.name == f"{stem}_transcript.md" and cand.path:
                    md_bytes = transcript_md.encode("utf-8")
                    wm.write_bytes(project.workspace_id, cand.path, md_bytes)
                    am.update(cand.artifact_id, size=len(md_bytes))
                    try:
                        with AssistantKnowledgeStore(wm.root_dir) as kstore:
                            kstore.upsert_document_index(
                                artifact_id=cand.artifact_id,
                                workspace_id=project.workspace_id,
                                filename=cand.name,
                                kind="text",
                                text=transcript_md,
                                page_count=1,
                                ocr_used=True,
                            )
                    except Exception as exc:
                        logger.debug(f"Transcript re-index skipped: {exc}")
                    break

            store.save(project)
            return {
                "ok": True,
                "project": project.model_dump(mode="json"),
                "translated_artifact_id": art.artifact_id,
                "image_url": f"/artifacts/{art.artifact_id}/download",
                "bubble_count": len(boxes),
            }
        finally:
            am.close()
            wm.close()

    return router

