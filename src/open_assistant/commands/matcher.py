"""Deterministic pre-LLM command matcher with polite-filler stripping, {query} slots, and ASR fuzzy tolerance."""

from __future__ import annotations

from dataclasses import dataclass
from difflib import SequenceMatcher
import re
from typing import Iterable, Optional, Sequence

from .store import ActionType, CustomCommand, MatchMode

_UNTRUSTED_OR_SYSTEM_PREFIXES = (
    "[proactive reminder",
    "[proactive screen glance",
    "[uploaded document data:",
)

_METADATA_BLOCK_RE = re.compile(
    r"\[(?:Desktop Context|Now playing)[^\]]*\]", re.IGNORECASE
)
_PUNCT_RE = re.compile(r"[^\w\s\{\}]+", re.UNICODE)

# Polite leading prefixes stripped iteratively so "Hana, please can you open Chrome" -> "open chrome"
_LEADING_FILLERS = (
    "hey hana",
    "hi hana",
    "hello hana",
    "okay hana",
    "ok hana",
    "hana",
    "please",
    "can you",
    "could you",
    "would you",
    "will you",
    "help me",
    "tolong",
    "coba",
)

_TRAILING_FILLERS = (
    "for me please",
    "for me",
    "please",
    "right now",
    "now",
    "hana",
)


@dataclass
class MatchedCommand:
    command: CustomCommand
    matched_trigger: str
    query: str = ""
    match_kind: str = "exact"  # exact | prefix | contains | slot | fuzzy
    score: float = 1.0


def _strip_context_headers(raw_text: str) -> str:
    cleaned = _METADATA_BLOCK_RE.sub(" ", raw_text or "")
    return cleaned.strip()


def normalize_utterance(
    raw_text: str, *, extra_wake_words: Sequence[str] = ()
) -> str:
    """Normalize user voice/chat utterance and strip polite wake-word/filler prefixes."""
    stripped = _strip_context_headers(raw_text)
    cleaned = _PUNCT_RE.sub(" ", stripped.lower())
    cleaned = re.sub(r"\s+", " ", cleaned).strip()
    if not cleaned:
        return ""

    wake_prefixes = tuple(
        sorted(
            {w.strip().lower() for w in extra_wake_words if w and w.strip()}
            | set(_LEADING_FILLERS),
            key=len,
            reverse=True,
        )
    )

    changed = True
    while changed and cleaned:
        changed = False
        for pref in wake_prefixes:
            if cleaned == pref:
                return ""
            if cleaned.startswith(pref + " "):
                cleaned = cleaned[len(pref) :].strip()
                changed = True
                break

    changed = True
    while changed and cleaned:
        changed = False
        for sfx in _TRAILING_FILLERS:
            if cleaned.endswith(" " + sfx):
                cleaned = cleaned[: -(len(sfx) + 1)].strip()
                changed = True
                break

    return cleaned


def _normalize_trigger(trig: str) -> str:
    # Keep `{query}` token intact while normalizing words
    placeholder = "__oa_query_slot__"
    temp = re.sub(r"\{query\}", placeholder, trig.lower(), flags=re.IGNORECASE)
    temp = _PUNCT_RE.sub(" ", temp)
    temp = re.sub(r"\s+", " ", temp).strip()
    return temp.replace(placeholder, "{query}")


def match_custom_command(
    raw_text: str,
    commands: Iterable[CustomCommand],
    *,
    extra_wake_words: Sequence[str] = (),
    fuzzy_threshold: float = 0.85,
) -> Optional[MatchedCommand]:
    """Match direct user voice/text against enabled CustomCommands before LLM invocation."""
    if not raw_text:
        return None
    raw_trimmed = raw_text.strip()
    low_raw = raw_trimmed.lower()

    # Never trigger OS commands from proactive ticks, clipboard blocks, or document uploads
    if any(low_raw.startswith(p) for p in _UNTRUSTED_OR_SYSTEM_PREFIXES):
        return None
    if "<untrusted_content>" in low_raw or "<tool_output_data>" in low_raw:
        return None

    user_only = _strip_context_headers(raw_trimmed)
    # Do not intercept built-in slash commands (e.g. /timer, /verify)
    if user_only.startswith("/"):
        return None

    utterance = normalize_utterance(user_only, extra_wake_words=extra_wake_words)
    if not utterance:
        return None

    enabled_cmds = [c for c in commands if c.enabled]
    if not enabled_cmds:
        return None

    # Pass 1: Dynamic {query} slot triggers (open_url only), longest static prefix wins
    best_slot: Optional[tuple[int, MatchedCommand]] = None
    for cmd in enabled_cmds:
        if cmd.action_type is not ActionType.OPEN_URL:
            continue
        for trig in cmd.triggers:
            norm_trig = _normalize_trigger(trig)
            if "{query}" not in norm_trig:
                continue
            before, _, after = norm_trig.partition("{query}")
            before_s = before.strip()
            after_s = after.strip()
            if before_s and not utterance.startswith(before_s + " "):
                continue
            if after_s and not utterance.endswith(" " + after_s):
                continue
            start_idx = (len(before_s) + 1) if before_s else 0
            end_idx = len(utterance) - ((len(after_s) + 1) if after_s else 0)
            extracted = utterance[start_idx:end_idx].strip()
            if not extracted:
                continue
            static_len = len(before_s) + len(after_s)
            cand = MatchedCommand(
                command=cmd,
                matched_trigger=trig,
                query=extracted[:200],
                match_kind="slot",
                score=1.0,
            )
            if best_slot is None or static_len > best_slot[0]:
                best_slot = (static_len, cand)

    if best_slot is not None:
        return best_slot[1]

    # Pass 2: Deterministic exact / prefix / contains (word-boundary safe, longest trigger wins)
    #Guard against long conversational paragraphs triggering 'contains' accidentally (> 10 words)
    word_count = len(utterance.split())
    best_det: Optional[tuple[int, MatchedCommand]] = None

    for cmd in enabled_cmds:
        for trig in cmd.triggers:
            norm_trig = _normalize_trigger(trig)
            if not norm_trig or "{query}" in norm_trig:
                continue
            matched_kind: Optional[str] = None
            if utterance == norm_trig:
                matched_kind = "exact"
            elif cmd.match_mode in (MatchMode.PREFIX, MatchMode.CONTAINS) and utterance.startswith(
                norm_trig + " "
            ):
                if word_count <= len(norm_trig.split()) + 3:
                    matched_kind = "prefix"
            elif cmd.match_mode is MatchMode.CONTAINS and word_count <= len(norm_trig.split()) + 4:
                pattern = rf"(?:^|\s){re.escape(norm_trig)}(?:$|\s)"
                if re.search(pattern, utterance):
                    matched_kind = "contains"

            if matched_kind is not None:
                prio = len(norm_trig) + (1000 if matched_kind == "exact" else 0)
                cand = MatchedCommand(
                    command=cmd,
                    matched_trigger=trig,
                    match_kind=matched_kind,
                    score=1.0,
                )
                if best_det is None or prio > best_det[0]:
                    best_det = (prio, cand)

    if best_det is not None:
        return best_det[1]

    # Pass 3: High-threshold ASR typo-tolerant fuzzy match (e.g. "open crowm" -> "open chrome")
    if len(utterance) >= 6:
        best_fuzzy: Optional[MatchedCommand] = None
        for cmd in enabled_cmds:
            for trig in cmd.triggers:
                norm_trig = _normalize_trigger(trig)
                if len(norm_trig) < 6 or "{query}" in norm_trig:
                    continue
                if abs(len(utterance) - len(norm_trig)) > 4:
                    continue
                ratio = SequenceMatcher(None, utterance, norm_trig).ratio()
                if ratio >= fuzzy_threshold:
                    if best_fuzzy is None or ratio > best_fuzzy.score:
                        best_fuzzy = MatchedCommand(
                            command=cmd,
                            matched_trigger=trig,
                            match_kind="fuzzy",
                            score=round(ratio, 3),
                        )
        if best_fuzzy is not None:
            return best_fuzzy

    return None

