"""Cross-platform Custom Voice & Action Commands framework (Windows + Linux, Web + Rust)."""

from .executor import (
    AppInstallStatus,
    CommandExecutionResult,
    build_resolved_url,
    check_app_installed,
    check_command_availability,
    execute_command_locally,
)
from .matcher import MatchedCommand, match_custom_command, normalize_utterance
from .store import (
    ActionType,
    CommandTarget,
    CustomCommand,
    CustomCommandCreate,
    CustomCommandStore,
    CustomCommandUpdate,
    MatchMode,
    get_custom_command_store,
)

__all__ = [
    "ActionType",
    "AppInstallStatus",
    "CommandExecutionResult",
    "CommandTarget",
    "CustomCommand",
    "CustomCommandCreate",
    "CustomCommandStore",
    "CustomCommandUpdate",
    "MatchMode",
    "MatchedCommand",
    "build_resolved_url",
    "check_app_installed",
    "check_command_availability",
    "execute_command_locally",
    "match_custom_command",
    "normalize_utterance",
]
