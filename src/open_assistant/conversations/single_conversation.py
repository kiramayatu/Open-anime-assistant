from typing import Union, List, Dict, Any, Optional
import asyncio
import json
from loguru import logger
import numpy as np

from .conversation_utils import (
    create_batch_input,
    process_agent_output,
    send_conversation_start_signals,
    process_user_input,
    finalize_conversation_turn,
    cleanup_conversation,
    EMOJI_LIST,
)
from .types import WebSocketSend
from .tts_manager import TTSTaskManager
from ..chat_history_manager import store_message
from ..service_context import ServiceContext

from ..agent.output_types import Actions, AudioOutput, DisplayText, SentenceOutput


def _is_companion_process_running() -> bool:
    import os
    from pathlib import Path
    import subprocess
    import sys

    try:
        if sys.platform.startswith("win"):
            out = subprocess.run(
                ["tasklist", "/FI", "IMAGENAME eq open-anime-assistant-desktop.exe"],
                capture_output=True,
                text=True,
                timeout=3,
                check=False,
            )
            return "open-anime-assistant-desktop.exe" in (out.stdout or "").lower()
        if sys.platform.startswith("linux"):
            proc_root = Path("/proc")
            if proc_root.is_dir():
                for entry in proc_root.iterdir():
                    if not entry.name.isdigit():
                        continue
                    try:
                        target = os.readlink(entry / "exe")
                        if os.path.basename(target.split(" ", 1)[0]) == "open-anime-assistant-desktop":
                            return True
                    except OSError:
                        continue
                return False
        out = subprocess.run(
            ["pgrep", "-x", "open-anime-assistant-desktop"],
            capture_output=True,
            text=True,
            timeout=3,
            check=False,
        )
        return out.returncode == 0 and bool((out.stdout or "").strip())
    except Exception:
        return False


async def _try_execute_custom_voice_command(
    *,
    input_text: str,
    websocket_send: WebSocketSend,
    client_uid: str,
    client_connections: Optional[Dict[str, Any]],
    is_loopback_client: bool,
    companion_client_uids: Optional[set[str]] = None,
) -> Optional[str]:
    """Match and execute a pre-LLM CustomCommand, returning Hana's spoken reply if matched."""
    from ..commands import (
        ActionType,
        build_resolved_url,
        check_app_installed,
        execute_command_locally,
        match_custom_command,
    )
    from ..commands.executor import format_spoken_reply
    from ..commands.store import get_custom_command_store

    store = get_custom_command_store()
    matched = match_custom_command(input_text, store.list_commands(enabled_only=True))
    if matched is None:
        return None

    cmd = matched.command
    if not is_loopback_client and not cmd.allow_from_web:
        return f"Sorry, '{cmd.name}' is restricted to local desktop access only."

    logger.info(
        f"Matched custom voice/action command '{cmd.id}' ({cmd.action_type.value}, "
        f"kind={matched.match_kind}, query={matched.query!r})"
    )

    if cmd.action_type is ActionType.OPEN_URL:
        try:
            url = build_resolved_url(cmd.target.url, query=matched.query)
        except ValueError:
            return "Sorry, that command has an invalid web link."
        await websocket_send(
            json.dumps(
                {
                    "type": "web-command-open-url",
                    "command_id": cmd.id,
                    "url": url,
                }
            )
        )
        return format_spoken_reply(cmd, query=matched.query)

    companion_sockets = []
    if client_connections and companion_client_uids:
        for cuid in list(companion_client_uids):
            ws = client_connections.get(cuid)
            if ws is not None:
                companion_sockets.append(ws)

    if cmd.action_type is ActionType.ASSISTANT_ACTION:
        if companion_sockets:
            payload = {
                "type": "desktop-command-exec",
                "command_id": cmd.id,
                "slash_command": cmd.target.slash_command,
            }
            delivered = 0
            for ws in companion_sockets:
                try:
                    await ws.send_json(payload)
                    delivered += 1
                except Exception:
                    pass
            if delivered > 0:
                return format_spoken_reply(cmd, query=matched.query)
        return "Please open the Desktop Companion so I can run that assistant shortcut."

    # LAUNCH_APP or MEDIA_CONTROL
    if is_loopback_client and cmd.action_type is ActionType.LAUNCH_APP:
        status = await asyncio.to_thread(check_app_installed, cmd.target)
        if not status.installed:
            return f"I couldn't find {cmd.name} installed on this computer."

    if companion_sockets:
        payload = {
            "type": "desktop-command-exec",
            "command_id": cmd.id,
            "query": matched.query,
        }
        delivered = 0
        for ws in companion_sockets:
            try:
                await ws.send_json(payload)
                delivered += 1
            except Exception:
                pass
        if delivered > 0:
            return format_spoken_reply(cmd, query=matched.query)

    if is_loopback_client:
        res = await asyncio.to_thread(execute_command_locally, cmd, query=matched.query)
        return res.spoken_reply

    return f"Please open the Desktop Companion on your PC so I can launch {cmd.name}."


async def process_single_conversation(
    context: ServiceContext,
    websocket_send: WebSocketSend,
    client_uid: str,
    user_input: Union[str, np.ndarray],
    images: Optional[List[Dict[str, Any]]] = None,
    session_emoji: str = np.random.choice(EMOJI_LIST),
    metadata: Optional[Dict[str, Any]] = None,
    on_history_updated: Optional[Any] = None,
    client_connections: Optional[Dict[str, Any]] = None,
    is_loopback_client: bool = True,
    companion_client_uids: Optional[set[str]] = None,
) -> str:
    """Process a single-user conversation turn

    Args:
        context: Service context containing all configurations and engines
        websocket_send: WebSocket send function
        client_uid: Client unique identifier
        user_input: Text or audio input from user
        images: Optional list of image data
        session_emoji: Emoji identifier for the conversation
        metadata: Optional metadata for special processing flags

    Returns:
        str: Complete response text
    """
    # Create TTSTaskManager for this conversation
    tts_manager = TTSTaskManager()
    full_response = ""  # Initialize full_response here

    try:
        # Send initial signals
        await send_conversation_start_signals(websocket_send)
        logger.info(f"New Conversation Chain {session_emoji} started!")

        # Process user input
        input_text = await process_user_input(
            user_input, context.asr_engine, websocket_send
        )

        # Create batch input
        batch_input = create_batch_input(
            input_text=input_text,
            images=images,
            from_name=context.character_config.human_name,
            metadata=metadata,
        )

        # Store user message (check if we should skip storing to history)
        skip_history = metadata and metadata.get("skip_history", False)
        if context.history_uid and not skip_history:
            store_message(
                conf_uid=context.character_config.conf_uid,
                history_uid=context.history_uid,
                role="human",
                content=input_text,
                name=context.character_config.human_name,
            )
            if callable(on_history_updated):
                try:
                    await on_history_updated(
                        context.character_config.conf_uid,
                        context.history_uid,
                        exclude_uid=client_uid,
                    )
                except Exception as sync_err:
                    logger.debug(f"Failed to broadcast human history sync: {sync_err}")

        if skip_history:
            logger.debug("Skipping storing user input to history (proactive speak)")

        logger.info(f"User input: {input_text}")
        if images:
            logger.info(f"With {len(images)} images")

        # Deterministic pre-LLM Custom Voice & Action Commands intercept
        matched_reply: Optional[str] = None
        if not images and not skip_history and isinstance(input_text, str) and input_text.strip():
            try:
                matched_reply = await _try_execute_custom_voice_command(
                    input_text=input_text,
                    websocket_send=websocket_send,
                    client_uid=client_uid,
                    client_connections=client_connections,
                    is_loopback_client=is_loopback_client,
                    companion_client_uids=companion_client_uids,
                )
            except Exception as cmd_err:
                logger.warning(f"Custom command intercept error: {cmd_err}")

        if matched_reply is not None:
            cmd_output = SentenceOutput(
                display_text=DisplayText(
                    text=matched_reply,
                    name=context.character_config.character_name,
                    avatar=context.character_config.avatar,
                ),
                tts_text=matched_reply,
                actions=Actions(),
            )
            response_part = await process_agent_output(
                output=cmd_output,
                character_config=context.character_config,
                live2d_model=context.live2d_model,
                tts_engine=context.tts_engine,
                websocket_send=websocket_send,
                tts_manager=tts_manager,
                translate_engine=context.translate_engine,
            )
            full_response = str(response_part) if response_part is not None else matched_reply
        else:
            try:
                # agent.chat yields Union[SentenceOutput, Dict[str, Any]]
                agent_output_stream = context.agent_engine.chat(batch_input)

                async for output_item in agent_output_stream:
                    if (
                        isinstance(output_item, dict)
                        and output_item.get("type") == "tool_call_status"
                    ):
                        # Handle tool status event: send WebSocket message
                        output_item["name"] = context.character_config.character_name
                        logger.debug(f"Sending tool status update: {output_item}")

                        await websocket_send(json.dumps(output_item))

                    elif isinstance(output_item, (SentenceOutput, AudioOutput)):
                        # Handle SentenceOutput or AudioOutput
                        response_part = await process_agent_output(
                            output=output_item,
                            character_config=context.character_config,
                            live2d_model=context.live2d_model,
                            tts_engine=context.tts_engine,
                            websocket_send=websocket_send,  # Pass websocket_send for audio/tts messages
                            tts_manager=tts_manager,
                            translate_engine=context.translate_engine,
                        )
                        # Ensure response_part is treated as a string before concatenation
                        response_part_str = (
                            str(response_part) if response_part is not None else ""
                        )
                        full_response += response_part_str  # Accumulate text response
                    else:
                        logger.warning(
                            f"Received unexpected item type from agent chat stream: {type(output_item)}"
                        )
                        logger.debug(f"Unexpected item content: {output_item}")

            except Exception as e:
                logger.exception(
                    f"Error processing agent response stream: {e}"
                )  # Log with stack trace
                await websocket_send(
                    json.dumps(
                        {
                            "type": "error",
                            "message": "Error processing agent response. Check server logs for details.",
                        }
                    )
                )
                # full_response will contain partial response before error
        # --- End processing agent response ---

        # Wait for any pending TTS tasks
        if tts_manager.task_list:
            await asyncio.gather(*tts_manager.task_list)
            await websocket_send(json.dumps({"type": "backend-synth-complete"}))

        # Emit memory provenance metadata if Hybrid RAG injected personal memories this turn
        recalled_mems = getattr(context.agent_engine, "_last_recalled_memories", None)
        if recalled_mems:
            try:
                setattr(context.agent_engine, "_last_recalled_memories", [])
                await websocket_send(
                    json.dumps({"type": "memory-provenance", "memories": recalled_mems})
                )
            except Exception as prov_exc:
                logger.debug(f"Memory provenance emit skipped: {prov_exc}")

        await finalize_conversation_turn(
            tts_manager=tts_manager,
            websocket_send=websocket_send,
            client_uid=client_uid,
        )

        if context.history_uid and full_response:  # Check full_response before storing
            store_message(
                conf_uid=context.character_config.conf_uid,
                history_uid=context.history_uid,
                role="ai",
                content=full_response,
                name=context.character_config.character_name,
                avatar=context.character_config.avatar,
            )
            logger.info(f"AI response: {full_response}")
            if callable(on_history_updated):
                try:
                    await on_history_updated(
                        context.character_config.conf_uid,
                        context.history_uid,
                        exclude_uid=client_uid,
                    )
                except Exception as sync_err:
                    logger.debug(f"Failed to broadcast AI history sync: {sync_err}")

        return full_response  # Return accumulated full_response

    except asyncio.CancelledError:
        logger.info(f"🤡👍 Conversation {session_emoji} cancelled because interrupted.")
        raise
    except Exception as e:
        logger.error(f"Error in conversation chain: {e}")
        await websocket_send(
            json.dumps({"type": "error", "message": "Conversation processing error. Check server logs for details."})
        )
        raise
    finally:
        cleanup_conversation(tts_manager, session_emoji)
