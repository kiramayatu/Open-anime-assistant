"""Network & SSRF safety helpers for outbound server-side URL validation."""

from __future__ import annotations

import ipaddress
import socket
from urllib.parse import urlparse

_BLOCKED_METADATA_HOSTS = {
    "metadata.google.internal",
    "metadata.goog",
    "metadata",
    "instance-data",
    "instance-data.ec2.internal",
}


def _check_ip_allowed(
    ip: ipaddress.IPv4Address | ipaddress.IPv6Address, *, allow_local: bool
) -> None:
    if ip.is_link_local:
        raise ValueError(
            f"Outbound URL host resolves to blocked link-local / metadata IP ({ip})."
        )
    if ip.is_unspecified or ip.is_multicast:
        raise ValueError(f"Outbound URL host resolves to disallowed IP ({ip}).")
    if isinstance(ip, ipaddress.IPv4Address) and ip in ipaddress.ip_network("0.0.0.0/8"):
        raise ValueError(f"Outbound URL host resolves to disallowed IP ({ip}).")
    if not allow_local and (ip.is_private or ip.is_loopback or ip.is_reserved):
        raise ValueError(f"Outbound URL host resolves to non-public IP ({ip}).")


def validate_outbound_url(
    url: str, *, allow_local: bool = True, require_dns: bool = False
) -> str:
    """Validate an outbound HTTP(S) URL and block SSRF link-local/metadata targets.

    By default ``allow_local=True`` permits loopback (Ollama/local TTS) and private
    homelab/Tailscale LAN addresses while unconditionally blocking non-HTTP(S) schemes
    and link-local cloud metadata endpoints (``169.254.0.0/16``, ``fe80::/10``,
    ``metadata.google.internal``, etc.).
    """
    cleaned = str(url or "").strip()
    if not cleaned:
        raise ValueError("Outbound URL cannot be empty.")

    parsed = urlparse(cleaned)
    scheme = (parsed.scheme or "").lower()
    if scheme not in ("http", "https"):
        raise ValueError("Outbound URL must use http:// or https://.")

    host = (parsed.hostname or "").strip().lower()
    if not host:
        raise ValueError("Outbound URL must include a valid hostname.")

    if host in _BLOCKED_METADATA_HOSTS:
        raise ValueError(f"Outbound URL host '{host}' is blocked (cloud metadata).")

    # Check literal IP addresses first
    try:
        ip_obj = ipaddress.ip_address(host)
    except ValueError:
        ip_obj = None

    if ip_obj is not None:
        _check_ip_allowed(ip_obj, allow_local=allow_local)
        return cleaned

    if host == "localhost" and not allow_local:
        raise ValueError("Outbound URL cannot target localhost.")

    # Best-effort DNS check to catch domains resolving to link-local/metadata IPs
    try:
        infos = socket.getaddrinfo(host, parsed.port or (443 if scheme == "https" else 80))
        for info in infos:
            addr_str = info[4][0]
            try:
                resolved_ip = ipaddress.ip_address(addr_str.split("%", 1)[0])
            except ValueError:
                continue
            _check_ip_allowed(resolved_ip, allow_local=allow_local)
    except ValueError:
        raise
    except OSError as exc:
        if require_dns:
            raise ValueError(
                f"Could not resolve external URL host '{host}' via DNS."
            ) from exc
        # DNS may be unavailable in offline/sandboxed environments; literal IP /
        # metadata hostname checks already passed, and live HTTP callers enforce
        # require_dns=True plus connected peer-IP verification.

    return cleaned

