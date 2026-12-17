# Security policy

## Reporting a vulnerability

Please report privately via GitHub Security Advisories on this repository
(assignee: maintainer), or by email to the address in the GitHub profile.
Do not open a public issue. We aim to acknowledge within 3 working days and
to coordinate a fix before disclosure.

## Scope notes

Nyx is a local/self-hosted tool whose threat model
(`docs/planning/05-engineering/security-and-compliance.md`) treats fetched
web content as hostile (`untrusted_web_content`). Reports are especially
welcome for: SSRF guard bypasses (fetch or render path), prompt-injection
paths from page content to tool use, sandbox/plugin escapes, credential or
profile leakage, and authentication/authorisation flaws across the
CLI/REST/MCP surfaces.

Render-path containment boundary (Phase 3 Batch 0, R1): browser
traffic containment is claimed for TCP only — HTTP(S)/WebSocket
traffic traverses Nyx's filtering proxy, and no other egress path
is claimed. WebRTC/QUIC **UDP egress is not contained**: the
`network_isolated` capability remains `false`, the netns UDP
containment spike could not be proven in the GitHub Actions
environment (environment-incapable verdict, 17 Dec 2026 — see
`docs/phase3/spike-r1-netns.md`), and an isolated launch fails
closed rather than ever running silently unisolated. Treat pages
that attempt WebRTC/MediaDevices/QUIC as able to emit direct UDP
until a capable-environment spike proves otherwise.

## Supported versions

Pre-1.0: only the latest `main` and the latest tagged release receive fixes.
