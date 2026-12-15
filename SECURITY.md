# Security Policy

## Supported Versions

Only the latest commit on `main` and the latest `desktop-v*` release receive security fixes.

## Reporting a Vulnerability

Please **do not** open a public GitHub issue for security vulnerabilities.

Instead, report vulnerabilities privately via GitHub Security Advisories:
- Go to the repository **Security → Advisories → Report a vulnerability**.
- Include steps to reproduce, affected files/endpoints, and potential impact.

## Homelab & Remote Deployment Guidance

Open Anime Assistant is designed for **personal / single-user self-hosting**. When exposing your homelab instance outside your home network:

1. **Use Tailscale (`tailscale serve`) or Cloudflare Tunnel + Cloudflare Access** instead of router port forwarding.
2. **Keep CORS tight:** By default, CORS only permits loopback origins. Set `OLV_ALLOWED_ORIGINS=https://your-tailnet-or-domain` (avoid `OLV_ALLOW_LAN_ORIGINS=1` unless you trust all devices on your LAN).
3. **Sign external webhooks:** Set `OLV_WEBHOOK_SECRET` when calling `/api/proactive/speak` from n8n or external automations (`X-Timestamp` + `X-Signature-256: sha256=<hmac>`).
4. **Rotate credentials on incident:**
   - Call `POST http://127.0.0.1:12393/api/security/rotate-key` from the host machine to immediately rotate the server `api_key`.
   - Rotate any exposed LLM/TTS/MCP provider keys in Web Studio → Settings.
   - Check `/api/diagnostics/metrics` and `[SECURITY]` log lines for `401`/`429` anomalies.

