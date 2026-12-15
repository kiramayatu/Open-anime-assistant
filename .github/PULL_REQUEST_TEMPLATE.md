## Summary
<!-- Describe what this PR changes and why -->

## Security & Human Review Checklist
- [ ] No hardcoded secrets, API keys, `.env`, `conf.yaml`, `*.sqlite3`, or private custom sprites committed
- [ ] Server-side auth (`verify_api_key`) and input validation enforced on any new/modified endpoints
- [ ] Untrusted external text (clipboard, window/media titles, OCR, MCP outputs) is sanitized/delimited against prompt injection
- [ ] Human review completed for all AI-assisted code changes
- [ ] Unit tests and linters (`cargo clippy -- -D warnings`, `cargo test`, Python tests) pass

