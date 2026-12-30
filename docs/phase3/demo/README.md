# Batch 6 thirty-second demo (hermetic CI leg)

A reproducible, clean-machine demo of the Phase 3 exit criterion 4
shape: install the Python SDK from a **locally built wheel** → run
`nyx mcp` over stdio → `scrape` a docs fixture page → `answer` a
question about it with a validated citation, all inside the
pre-registered timing budget.

**Timing definition (pre-registered, `docs/phase3/PHASE3.md` Batch 6
entry):** MCP launch (the demo client spawns `nyx mcp`) → final
`answer` tool result **≤ 30 s**. Build/install time is timed
separately and excluded.

**R11 (publication gate):** trademark clearance is still
**outstanding** (owner gate). The demo therefore installs the
**locally built `nyx-py` wheel** (PyPI name `nyx-py`, import name
`nyx`) — never `pip install nyx`, never a bare `nyx` crate — and uses
the locally/CI-built `nyx` binary found via `NYX_BINARY`. A green
local-wheel demo is **not** publication and is never worded as
“shipped”; the publish leg stays gated on R11.

**The LLM is a stub.** `stub_llm.py` is a deterministic,
stdlib-only OpenAI-compatible **stub** (labelled as such in its
docstring, HTTP `Server` header and responses). It answers from the
delimited page content in the prompt with fixed keyword rules over
this fixture’s facts and reports deterministic usage. It exists so
Nyx’s real retrieval, citation-validation and `llm_usage` accounting
run end to end hermetically. The Claude Code real-client leg is
**not** this script: its availability is checked separately and
recorded honestly (see the Batch 6 status in `PHASE3.md`); no other
MCP client is dressed up as Claude Code.

**Live-view honesty note (security Batch 5 condition):** nothing in
this demo presents screenshot-poll as live view for credentialed
profiles (demo profiles are uncredentialed loopback fixtures).
Wherever screencast is mentioned, the R12 partial-pass wording is
kept verbatim: “52 ack-flow-controlled frames/65.2 s on pinned
Chromium 159.0.8154.59 under proxy-pointed launch; 0.80 fps
stimulus-bound (max sustainable fps unmeasured/unclaimed); JPEG
8,452–38,396 bytes mean 28,825 at 1280×800 q80; ack mean 0 ms/max
2 ms; resumed after 3 s slow-consumer pause; probe ≥60 bar failed
in-log (R12_VERDICT_FAIL) and partial-pass is disclosed mapping, not
probe-bar pass.”

## Files

| File | Purpose |
|---|---|
| `site/` | Committed 3-page docs fixture (`index`, `guide`, `api`) with known facts |
| `fixture_server.py` | Loopback static server for `site/` (stdlib only; prints `NYX_FIXTURE_PORT=<n>`) |
| `stub_llm.py` | Deterministic OpenAI-compatible **stub** LLM (stdlib only; prints `NYX_STUB_LLM_PORT=<n>`) |
| `demo_client.py` | Stdio MCP client (newline-delimited JSON, rmcp stdio framing): initialize → tools/list → scrape → answer, with assertions and a transcript |

## Clean-machine reproduction

Prerequisites: Rust toolchain for the workspace MSRV (1.94), Python
≥ 3.11 (`sdks/nyx-python` requires ≥3.11), and network access only
for crates.io / PyPI build-time dependencies. No browser is needed
for this leg (`scrape` uses `render: "never"`).

```bash
# 0. Build the nyx binary (release) and remember its path.
cargo build --release -p nyx-cli
export NYX_BINARY="$PWD/target/release/nyx"

# 1. Fresh venv; build the LOCAL wheel from sdks/nyx-python and install
#    the wheel FILE (never `pip install nyx` — see R11 above).
python3 -m venv .venv
.venv/bin/python --version
.venv/bin/pip --version
.venv/bin/pip wheel ./sdks/nyx-python -w dist
.venv/bin/pip install dist/nyx_py-*.whl
.venv/bin/python -c "import nyx; print('nyx-py import ok')"

# 2. Start the loopback docs fixture and the stub LLM; note the ports
#    printed as the first line of each server's stdout.
python3 docs/phase3/demo/fixture_server.py > /tmp/demo-fixture.log 2>&1 &
python3 docs/phase3/demo/stub_llm.py       > /tmp/demo-stub.log 2>&1 &
FIXTURE_PORT=$(sed -n 's/.*NYX_FIXTURE_PORT=\([0-9]*\).*/\1/p' /tmp/demo-fixture.log | head -n1)
STUB_PORT=$(sed -n 's/.*NYX_STUB_LLM_PORT=\([0-9]*\).*/\1/p' /tmp/demo-stub.log | head -n1)

# 3. Run the demo. NYX_DB points at a throwaway database; NYX_LLM_*
#    points Nyx's provider config at the stub (operator config only —
#    MCP parameters never carry keys or endpoints).
NYX_DB="$(mktemp -u)/demo.db" \
NYX_LLM_PROVIDER=openai-compat \
NYX_LLM_BASE_URL="http://127.0.0.1:$STUB_PORT" \
NYX_LLM_MODEL=nyx-stub \
NYX_LLM_API_KEY=stub-key-not-a-secret \
NYX_BINARY="$NYX_BINARY" \
  .venv/bin/python docs/phase3/demo/demo_client.py \
    --fixture-base "http://127.0.0.1:$FIXTURE_PORT" \
    --out demo-transcript.json
```

Expected output ends with `DEMO_OK elapsed_mcp_launch_to_answer=<≤30>s`,
a `DEMO_CITATION snapshot_id=… url=…/guide.html` line and a
`DEMO_LLM_USAGE {…}` line. The transcript JSON records every step,
the citation resolution and the measured elapsed time.

### Principal mode

The client defaults to `nyx mcp --as-owner` under a PTY it allocates
itself (`--as-owner` is TTY-gated by design). This is the local-owner
persona: sync-scrape snapshots are owner-visible (carried R9
boundary), which is what makes the scrape→answer round trip readable
in one principal. The `answer` call resolves its source by the
snapshot id (`sha256:…`) that `scrape` returned: sync-scrape
snapshots are stored without a pages-row URL linkage in v1, so
url-based source resolution cannot find them (observed in CI run
52584509532; the client now asserts citation [1] binds to that exact
snapshot id). For a provisioned agent whose corpus already
contains the fixture snapshot, pass `--agent NAME` (plain pipes, no
PTY). The CI leg uses the default owner-PTY mode.

## CI leg

`.github/workflows/demo.yml` (dispatch-only) performs exactly the
steps above on a fresh `ubuntu-latest` runner: builds `nyx`, builds +
installs the local `nyx-py` wheel into a fresh venv (recording
Python/pip versions), starts fixture + stub, runs the client against
the stub, asserts fact + citation + `llm_usage` + ≤30 s, and uploads
the transcript artefact.
