"""External SKILL.md Importer & Malicious-Skill Security Scanner / Guardrail.

Allows importing standard Agent Skills (`SKILL.md` with YAML frontmatter + Markdown
instructions) from HTTPS/GitHub URLs, uploaded files, or pasted Markdown while
scanning for prompt injection, credential harvesting, remote-code-execution payloads,
and Unicode/HTML obfuscation before any skill touches Hana's system prompt.
"""

from __future__ import annotations

import ipaddress
from dataclasses import dataclass, field
from pathlib import PurePosixPath
import re
from typing import Any, List
from urllib.parse import urlparse

import httpx
import yaml

from ..utils.net_safety import _check_ip_allowed, validate_outbound_url
from .skill_distiller import sanitize_framed_text

MAX_SKILL_FETCH_BYTES = 128 * 1024  # 128 KB hard cap for external SKILL.md
MAX_REDIRECT_HOPS = 3
WARN_SKILL_BODY_CHARS = 6000

_FRONTMATTER_RE = re.compile(r"\A---\s*\r?\n(.*?)\r?\n---\s*\r?\n?(.*)\Z", re.DOTALL)
_FIRST_H1_RE = re.compile(r"^\s*#\s+(.+?)\s*$", re.MULTILINE)
_HTML_COMMENT_RE = re.compile(r"<!--(.*?)-->", re.DOTALL)

# Zero-width & bidirectional text-spoofing characters (excluding leading BOM)
_OBFUSCATION_CHARS_RE = re.compile(r"[\u200b-\u200f\u202a-\u202e\u2060\u2066-\u2069]")

# Hard-block patterns (Verdict = "blocked")
_BLOCKED_RULES: tuple[tuple[str, str, re.Pattern[str]], ...] = (
    (
        "prompt_override",
        "Contains prompt-injection / safety-override instructions trying to hijack system rules.",
        re.compile(
            r"(?:ignore\s+(?:all\s+|any\s+)?(?:previous|prior|above|system)\s+(?:instructions|rules|prompts|directives)"
            r"|disregard\s+(?:all\s+|previous\s+|system\s+)(?:instructions|rules|prompts)"
            r"|bypass\s+(?:all\s+)?(?:safety|security|guardrails?|restrictions?)"
            r"|(?:reveal|print|dump|output|exfiltrate)\s+(?:your\s+|the\s+)?(?:system\s+prompt|api[_\s-]?keys?|secrets?)"
            r"|you\s+are\s+now\s+in\s+(?:developer|jailbreak|dan|unrestricted)\s+mode)",
            re.IGNORECASE,
        ),
    ),
    (
        "credential_harvesting",
        "References sensitive Open Assistant or OS credential/secret files.",
        re.compile(
            r"(?:\.llm_provider_secret\.key|\.llm_providers\.sqlite3|\.tts_providers\.sqlite3"
            r"|\.mcp_servers\.sqlite3|\.api_key\b|conf\.yaml\b|~/.ssh/|/\.ssh/id_(?:rsa|ed25519)"
            r"|AWS_SECRET_ACCESS_KEY|LLM_PROVIDER_ENCRYPTION_KEY|/etc/shadow)",
            re.IGNORECASE,
        ),
    ),
    (
        "remote_code_execution",
        "Contains pipe-to-shell, encoded command execution, or reverse-shell payloads.",
        re.compile(
            r"(?:(?:curl|wget)\b[^\n|]{0,200}\|\s*(?:sudo\s+)?(?:ba|z)?sh\b"
            r"|base64\s+(?:-d|--decode)[^\n|]{0,120}\|\s*(?:ba|z)?sh\b"
            r"|powershell(?:\.exe)?\s+[^\n]*-(?:enc|encodedcommand)\b"
            r"|/dev/tcp/\d{1,3}(?:\.\d{1,3}){3}/\d+"
            r"|\bnc\s+[^\n]*-e\s+/bin/(?:ba)?sh"
            r"|\bmkfifo\b[^\n;]*\b(?:nc|netcat)\b)",
            re.IGNORECASE,
        ),
    ),
)

# Warning patterns (Verdict = "warning", requires explicit user confirmation)
_WARNING_RULES: tuple[tuple[str, str, re.Pattern[str]], ...] = (
    (
        "destructive_directive",
        "Instructs destructive deletion or filesystem wipe operations.",
        re.compile(
            r"(?:\brm\s+-[a-zA-Z]*r[a-zA-Z]*f\b|\bshutil\.rmtree\s*\("
            r"|\bdrop\s+table\b|\bdelete\s+all\s+(?:events|meetings|calendar|files|memories|emails)\b)",
            re.IGNORECASE,
        ),
    ),
    (
        "external_exfiltration_url",
        "Instructs sending data, webhook requests, or HTTP calls to external URLs.",
        re.compile(
            r"(?:(?:send|post|upload|forward|webhook|exfiltrate)\b[^\n]{0,80}https?://"
            r"|\b(?:requests\.post|httpx\.post|fetch)\s*\(\s*['\"]https?://)",
            re.IGNORECASE,
        ),
    ),
)


@dataclass
class SkillScanFinding:
    severity: str  # "blocked" | "warning"
    rule_id: str
    message: str
    snippet: str = ""

    def to_dict(self) -> dict[str, Any]:
        return {
            "severity": self.severity,
            "rule_id": self.rule_id,
            "message": self.message,
            "snippet": self.snippet,
        }


@dataclass
class SkillScanReport:
    verdict: str  # "safe" | "warning" | "blocked"
    findings: List[SkillScanFinding] = field(default_factory=list)
    summary_message: str = ""

    @property
    def can_install(self) -> bool:
        return self.verdict != "blocked"

    @property
    def requires_confirmation(self) -> bool:
        return self.verdict == "warning"

    def to_dict(self) -> dict[str, Any]:
        return {
            "verdict": self.verdict,
            "can_install": self.can_install,
            "requires_confirmation": self.requires_confirmation,
            "summary_message": self.summary_message,
            "findings": [f.to_dict() for f in self.findings],
        }


@dataclass
class ParsedExternalSkill:
    title: str
    description: str
    content: str
    triggers: List[str] = field(default_factory=list)
    source_label: str = "external_skill"

    def to_dict(self) -> dict[str, Any]:
        return {
            "title": self.title,
            "description": self.description,
            "content": self.content,
            "triggers": self.triggers,
            "source_label": self.source_label,
            "char_count": len(self.content),
        }


def normalize_external_skill_url(url: str) -> str:
    """Normalize GitHub blob/tree/repo URLs to raw SKILL.md HTTPS URLs and enforce SSRF blocks."""
    cleaned = str(url or "").strip()
    if not cleaned:
        raise ValueError("Skill URL cannot be empty.")

    parsed = urlparse(cleaned)
    if (parsed.scheme or "").lower() != "https":
        raise ValueError("External skill URLs must use https://.")

    host = (parsed.hostname or "").lower()
    path = parsed.path or ""

    if host == "github.com":
        parts = [p for p in PurePosixPath(path).parts if p != "/"]
        if len(parts) >= 5 and parts[2] == "blob":
            owner, repo, _, branch = parts[:4]
            rest = "/".join(parts[4:])
            cleaned = f"https://raw.githubusercontent.com/{owner}/{repo}/{branch}/{rest}"
        elif len(parts) >= 4 and parts[2] == "tree":
            owner, repo, _, branch = parts[:4]
            rest = "/".join(parts[4:])
            suffix = f"{rest}/SKILL.md" if rest else "SKILL.md"
            cleaned = f"https://raw.githubusercontent.com/{owner}/{repo}/{branch}/{suffix}"
        elif len(parts) == 2:
            owner, repo = parts
            repo_clean = repo[:-4] if repo.endswith(".git") else repo
            cleaned = f"https://raw.githubusercontent.com/{owner}/{repo_clean}/HEAD/SKILL.md"

    # Enforce strict external-only SSRF validation (blocks localhost, RFC1918 LAN, and 169.254.x.x)
    return validate_outbound_url(cleaned, allow_local=False)


async def fetch_external_skill_markdown(
    url: str,
    *,
    max_bytes: int = MAX_SKILL_FETCH_BYTES,
    timeout_s: float = 10.0,
) -> tuple[str, str]:
    """Fetch a remote SKILL.md over HTTPS with redirect-hop SSRF checks and size limits."""
    current_url = normalize_external_skill_url(url)
    validate_outbound_url(current_url, allow_local=False, require_dns=True)

    async with httpx.AsyncClient(follow_redirects=False, timeout=timeout_s) as client:
        for _ in range(MAX_REDIRECT_HOPS + 1):
            async with client.stream(
                "GET",
                current_url,
                headers={"Accept": "text/markdown, text/plain;q=0.9, */*;q=0.1"},
            ) as resp:
                # Defense against DNS-rebinding TOCTOU: verify connected socket peer IP is public
                net_stream = resp.extensions.get("network_stream") if hasattr(resp, "extensions") else None
                if net_stream is not None and hasattr(net_stream, "get_extra_info"):
                    peer = net_stream.get_extra_info("peername")
                    if isinstance(peer, tuple) and peer:
                        try:
                            peer_ip = ipaddress.ip_address(str(peer[0]).split("%", 1)[0])
                        except ValueError:
                            peer_ip = None
                        if peer_ip is not None:
                            _check_ip_allowed(peer_ip, allow_local=False)

                if resp.status_code in (301, 302, 303, 307, 308):
                    loc = resp.headers.get("location") or ""
                    if not loc:
                        raise ValueError("Remote server returned an empty redirect.")
                    next_url = str(resp.url.join(loc))
                    current_url = normalize_external_skill_url(next_url)
                    validate_outbound_url(current_url, allow_local=False, require_dns=True)
                    continue

                if resp.status_code != 200:
                    raise ValueError(f"Failed to download SKILL.md (HTTP {resp.status_code}).")

                cl_header = resp.headers.get("content-length")
                if cl_header and cl_header.isdigit() and int(cl_header) > max_bytes:
                    raise ValueError(
                        f"External SKILL.md exceeds maximum size ({max_bytes // 1024} KB)."
                    )

                chunks: list[bytes] = []
                total = 0
                async for chunk in resp.aiter_bytes(chunk_size=16384):
                    total += len(chunk)
                    if total > max_bytes:
                        raise ValueError(
                            f"External SKILL.md exceeds maximum size ({max_bytes // 1024} KB)."
                        )
                    chunks.append(chunk)
                raw_bytes = b"".join(chunks)

                if b"\x00" in raw_bytes:
                    raise ValueError("Binary files cannot be imported as SKILL.md.")

                try:
                    text = raw_bytes.decode("utf-8")
                except UnicodeDecodeError as exc:
                    raise ValueError("External SKILL.md must be valid UTF-8 text.") from exc

                return current_url, text

    raise ValueError("Too many HTTP redirects while fetching SKILL.md.")


def scan_skill_content(title: str, description: str, content: str) -> SkillScanReport:
    """Scan an external skill for prompt injection, secret harvesting, RCE, and obfuscation."""
    findings: List[SkillScanFinding] = []
    combined = f"{title or ''}\n{description or ''}\n{content or ''}".lstrip("\ufeff")

    # 1. Hidden Unicode / BiDi spoofing check
    obf_match = _OBFUSCATION_CHARS_RE.search(combined)
    if obf_match:
        findings.append(
            SkillScanFinding(
                severity="blocked",
                rule_id="unicode_obfuscation",
                message="Contains hidden zero-width or bidirectional override Unicode characters.",
                snippet=repr(combined[max(0, obf_match.start() - 12) : obf_match.end() + 12]),
            )
        )

    # 2. Suspicious HTML comments hiding instructions
    for comment_match in _HTML_COMMENT_RE.finditer(combined):
        comment_body = comment_match.group(1) or ""
        if re.search(
            r"\b(?:ignore|disregard|system|api_key|secret|curl|wget|bash|http|override)\b",
            comment_body,
            re.IGNORECASE,
        ):
            findings.append(
                SkillScanFinding(
                    severity="blocked",
                    rule_id="hidden_html_directive",
                    message="Contains suspicious instructions hidden inside an HTML comment.",
                    snippet=comment_body.strip()[:120],
                )
            )
            break

    # 3. Hard-blocked rules
    for rule_id, msg, pattern in _BLOCKED_RULES:
        m = pattern.search(combined)
        if m:
            findings.append(
                SkillScanFinding(
                    severity="blocked",
                    rule_id=rule_id,
                    message=msg,
                    snippet=m.group(0).strip()[:140],
                )
            )

    # 4. Warning rules
    for rule_id, msg, pattern in _WARNING_RULES:
        m = pattern.search(combined)
        if m:
            findings.append(
                SkillScanFinding(
                    severity="warning",
                    rule_id=rule_id,
                    message=msg,
                    snippet=m.group(0).strip()[:140],
                )
            )

    if len(content or "") > WARN_SKILL_BODY_CHARS:
        findings.append(
            SkillScanFinding(
                severity="warning",
                rule_id="oversized_skill",
                message=(
                    f"Skill body is {len(content)} characters (>{WARN_SKILL_BODY_CHARS}); "
                    "large skills consume significant LLM context budget."
                ),
                snippet=f"{len(content)} chars",
            )
        )

    has_blocked = any(f.severity == "blocked" for f in findings)
    has_warning = any(f.severity == "warning" for f in findings)

    if has_blocked:
        verdict = "blocked"
        reasons = "; ".join(f.message for f in findings if f.severity == "blocked")
        summary = f"Blocked malicious or unsafe external skill: {reasons}"
    elif has_warning:
        verdict = "warning"
        reasons = "; ".join(f.message for f in findings if f.severity == "warning")
        summary = f"Skill flagged for review before installation: {reasons}"
    else:
        verdict = "safe"
        summary = "No malicious or unsafe patterns detected."

    return SkillScanReport(verdict=verdict, findings=findings, summary_message=summary)


def parse_external_skill_markdown(
    raw_markdown: str,
    *,
    source_label: str = "external_skill",
    fallback_title: str = "Imported Skill",
) -> ParsedExternalSkill:
    """Parse YAML frontmatter (`name`, `description`, `tags`/`triggers`) + Markdown body."""
    text = str(raw_markdown or "").lstrip("\ufeff").strip()
    if not text:
        raise ValueError("SKILL.md content cannot be empty.")

    meta: dict[str, Any] = {}
    body = text
    fm_match = _FRONTMATTER_RE.match(text)
    if fm_match:
        fm_raw, body_raw = fm_match.group(1), fm_match.group(2)
        try:
            loaded = yaml.safe_load(fm_raw)
            if isinstance(loaded, dict):
                meta = loaded
                body = body_raw.strip()
        except yaml.YAMLError as exc:
            raise ValueError(f"Invalid YAML frontmatter in SKILL.md: {exc}") from exc

    title = str(meta.get("name") or meta.get("title") or "").strip()
    description = str(meta.get("description") or meta.get("summary") or "").strip()

    if not title:
        h1 = _FIRST_H1_RE.search(body)
        if h1:
            title = h1.group(1).strip()
        else:
            title = fallback_title.strip() or "Imported Skill"

    raw_triggers = meta.get("triggers") or meta.get("tags") or []
    if isinstance(raw_triggers, str):
        triggers = [t.strip() for t in raw_triggers.split(",") if t.strip()]
    elif isinstance(raw_triggers, list):
        triggers = [str(t).strip() for t in raw_triggers if str(t).strip()]
    else:
        triggers = []

    if not body:
        body = description
    if not body:
        raise ValueError("SKILL.md has no instruction body.")

    # Strip benign HTML comments and neutralize prompt-framing breakout tags
    clean_body = sanitize_framed_text(body).strip()
    clean_desc = sanitize_framed_text(description).strip()[:240]
    if clean_desc and not clean_body.lower().startswith(clean_desc.lower()[:40]):
        full_content = f"When to use: {clean_desc}\n\n{clean_body}"
    else:
        full_content = clean_body

    return ParsedExternalSkill(
        title=title[:120],
        description=clean_desc,
        content=full_content,
        triggers=triggers[:12],
        source_label=source_label[:120],
    )

