# Real-client demo transcripts — criterion 4 addendum (31 December 2026)

Raw, redacted evidence for the Phase 3 criterion 4 real-client leg
appended to `docs/phase3/PHASE3.md` (“Criterion 4 addendum —
real-client leg (31 Dec 2026)”). The signed exit declaration and its
criterion 1–3 text are unchanged; this directory is additive evidence
only.

## Files

| File | What it is |
|---|---|
| `opencode-real-client-2026-12-31.jsonl` | Full `--format json` event stream of one non-interactive OpenCode run (agent `build`, model `openrouter/openrouter/free`) driving Nyx over stdio MCP: `nyx scrape` then `nyx answer` (via OpenCode’s MCP `execute` tool), with the final cited answer as text. |
| `opencode-mcp-list-excerpt-2026-12-31.txt` | Excerpt of `opencode mcp list` under the temp `OPENCODE_CONFIG` (see below): the single transport-evidence line `✓ nyx connected`. |
| `inspector-tools-list-2026-12-31.json` | MCP Inspector 2.21.0 CLI `tools/list` output against the same Nyx binary: 29 tools, `answer` present (real, not a stub). |
| `inspector-calls-2026-12-31.json` | Inspector CLI `tools/call` results for `scrape` (guide page) and `answer` (snapshot-id resolved), both citation-bound. Transport-level evidence only — Inspector is not an LLM agent client. |
| `agent-mode-diagnostic-2026-12-31.json` | Diagnostic (not a pass): the hermetic demo client in `--agent demo-agent` pipe mode. `scrape` succeeds but `answer` returns `snapshot 'sha256:21de…' not found` — sync-scrape snapshots carry no job/dataset/session linkage, so they are invisible to a non-owner principal (carried R9(i) residual). This is why the real-client legs below use the hermetic demo’s established owner-PTY principal mode. |

## How the legs were run (summary)

- **Binary (CI-built; no local compilation):** GitHub Actions
  `release-smoke` run 52883860045, job `build-release (linux-arm64)`
  163718935241, artefact `nyx-linux-arm64`, sha256
  `4cce4a8300e311485e7adf4ba5eec82eb8bfde73c1cc01d1e9540e1683c592d2`
  (`nyx 0.1.0`). The earlier x86-64 artefact from run 52882118354 at
  `61db3a0` cannot execute on this aarch64 machine (missing
  `ld-linux-x86-64.so.2`); run 52883860045 is at `7e0e6ee`, whose only
  diff from `61db3a0` is the workflow matrix entry that produced the
  arm64 job. No `cargo` build/test was run locally.
- **Fixture + stub:** committed `fixture_server.py` (loopback docs
  site) and `stub_llm.py` (labelled OpenAI-compatible stub) run
  locally with Python. Ports in the transcripts (44715/42733 in the
  OpenCode run) are ephemeral and run-specific.
- **OpenCode config:** project/temp config only — the user’s global
  config was not modified. `OPENCODE_CONFIG` pointed at a temp
  `opencode.json` declaring the `nyx` stdio MCP server with
  `NYX_DB` (throwaway DB) and `NYX_LLM_*` pointed at the stub.
  `opencode mcp list` reported `✓ nyx connected`.
- **Principal mode (both real-client legs):** owner-PTY via a
  transparent PTY relay in the temp directory — the same mechanism
  as the CI hermetic leg’s `demo_client.py` owner-PTY mode
  (`nyx mcp --as-owner` requires a TTY; MCP clients spawn pipes).
  The relay forwards bytes unchanged; the binary, the TTY gate and
  the wire protocol are unchanged. A provisioned `demo-agent`
  principal was also created in the throwaway DB for the diagnostic
  above; its API key was written only to a temp file and appears in
  no transcript.
- **Inspector:** pinned `@modelcontextprotocol/inspector@2.21.0`
  (`--version` prints `2.21.0`), run via `npx -y … --cli` in CLI
  mode (`tools/list`, then `tools/call` for `scrape` and `answer`),
  with `HOME` and the Inspector catalog redirected into the temp
  directory.
- **Redaction:** transcripts contain the stub key nowhere (it is the
  committed placeholder `stub-key-not-a-secret`, set only in process
  environment), no credential values, and no absolute home paths
  (checked by grep for `stub-key`, `Authorization` and the home
  prefix before commit). Session/tool ids and ephemeral loopback
  ports are retained as run provenance.

Success assertions are recorded in the PHASE3.md addendum; the
citation in every leg binds to scrape snapshot
`sha256:21de0cd2748a4827c49bfabf4a2f56582120a357b040552739441341587fb1f4`
with answer text “The guide says the fixture needs no build
step[1].” (stub `llm_usage` 133+9=142).
