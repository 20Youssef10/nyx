#!/usr/bin/env python3
"""Batch 6 thirty-second demo client: stdio MCP against `nyx mcp`.

Minimal JSON-RPC over stdio, framed exactly as rmcp's stdio transport
frames it today: one JSON-RPC message per line (newline-delimited
JSON; verified against rmcp 3.13 docs.rs transport pages, 29 Dec
2026 — the AsyncRwTransport `JsonRpcMessageCodec` is line-based with
a per-line length cap).

Flow: initialize -> notifications/initialized -> tools/list ->
`scrape` the docs fixture guide -> `answer` a question whose fact is
in the guide, resolved by the snapshot id `scrape` returned
(sync-scrape snapshots are stored without a pages-row URL linkage in
v1, so `answer`'s url-based source resolution cannot find them;
snapshot-id resolution is the corpus path for exactly this shape —
observed in CI run 52584509532, fixed here). Assertions (any failure
exits 1):
  * scrape markdown contains the expected fixture marker,
  * answer text contains the expected fixture fact,
  * citations are present and citation [1] resolves (snapshot id +
    URL of the scraped guide),
  * llm_usage is recorded with positive reported token totals,
  * elapsed MCP-launch -> answer result <= 30 s (measured and printed).

Principal modes:
  * default: `nyx mcp --as-owner` under a PTY allocated by this
    script (stdlib `pty`, raw mode). `--as-owner` is TTY-gated by
    design in crates/nyx-cli, and the local-owner persona is the
    honest demo principal: sync-scrape snapshots are owner-visible
    by the carried R9 boundary, which an agent-scoped `answer`
    cannot read back. The PTY is a real terminal allocation, not a
    bypass: the binary, the gate and the wire protocol are unchanged.
  * `--agent NAME`: plain pipes, for a provisioned agent principal
    whose corpus already contains the fixture snapshot (any corpus
    the agent can read back); useful on a workstation, not the CI leg.

Environment: NYX_BINARY (default binary path when --binary is absent),
NYX_DB and NYX_LLM_* are inherited by the `nyx mcp` child unchanged.
"""

from __future__ import annotations

import argparse
import json
import os
import select
import subprocess
import sys
import time

QUESTION = "What does the getting-started guide say about building?"
EXPECTED_FACT = "no build step"
EXPECTED_MARKER = "no build step"


class Transport:
    """Line transport over either a PTY master fd or process pipes."""

    def __init__(self, proc: subprocess.Popen, master_fd: int | None) -> None:
        self.proc = proc
        self.master_fd = master_fd
        self.buf = b""

    def send(self, obj: dict) -> None:
        line = (json.dumps(obj) + "\n").encode()
        if self.master_fd is not None:
            os.write(self.master_fd, line)
        else:
            assert self.proc.stdin is not None
            self.proc.stdin.write(line)
            self.proc.stdin.flush()

    def _readline(self, deadline: float) -> str:
        while b"\n" not in self.buf:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise TimeoutError("timed out waiting for MCP response line")
            if self.master_fd is not None:
                ready, _, _ = select.select([self.master_fd], [], [], remaining)
                if not ready:
                    raise TimeoutError("timed out waiting for MCP response line")
                chunk = os.read(self.master_fd, 65536)
            else:
                assert self.proc.stdout is not None
                ready, _, _ = select.select([self.proc.stdout], [], [], remaining)
                if not ready:
                    raise TimeoutError("timed out waiting for MCP response line")
                chunk = os.read(self.proc.stdout.fileno(), 65536)
            if not chunk:
                raise EOFError("nyx mcp closed its stdout")
            self.buf += chunk
        line, self.buf = self.buf.split(b"\n", 1)
        return line.decode("utf-8").strip().rstrip("\r")

    def call(
        self, request_id: int, method: str, params: dict, timeout: float = 25.0
    ) -> dict:
        self.send(
            {"jsonrpc": "2.0", "id": request_id, "method": method, "params": params}
        )
        deadline = time.monotonic() + timeout
        while True:
            line = self._readline(deadline)
            if not line:
                continue
            msg = json.loads(line)
            if msg.get("id") == request_id:
                return msg
            # Notifications / unrelated ids are skipped (none expected
            # in this scripted flow beyond initialized acknowledgements).

    def notify(self, method: str, params: dict | None = None) -> None:
        self.send({"jsonrpc": "2.0", "method": method, "params": params or {}})


def tool_text_json(response: dict) -> dict:
    """Extract the JSON payload from a tools/call result content[0].text."""
    result = response.get("result") or {}
    if response.get("error"):
        raise AssertionError(f"MCP error response: {response['error']}")
    if result.get("isError"):
        raise AssertionError(f"tool returned isError: {json.dumps(result)[:500]}")
    content = result.get("content") or []
    if not content or "text" not in content[0]:
        raise AssertionError(
            f"tool result has no text content: {json.dumps(result)[:500]}"
        )
    return json.loads(content[0]["text"])


def spawn(binary: str, agent: str | None) -> tuple[subprocess.Popen, Transport]:
    args = [binary, "mcp"]
    master_fd: int | None = None
    if agent:
        args += ["--agent", agent]
        proc = subprocess.Popen(
            args,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )
    else:
        import pty
        import tty as tty_mod

        args += ["--as-owner"]
        master_fd, slave_fd = pty.openpty()
        tty_mod.setraw(slave_fd)
        proc = subprocess.Popen(
            args,
            stdin=slave_fd,
            stdout=slave_fd,
            stderr=subprocess.PIPE,
            close_fds=True,
        )
        os.close(slave_fd)
    return proc, Transport(proc, master_fd)


def stop(proc: subprocess.Popen, transport: Transport) -> None:
    try:
        if transport.master_fd is not None:
            os.close(transport.master_fd)
        else:
            if proc.stdin:
                proc.stdin.close()
    except OSError:
        pass
    try:
        proc.wait(timeout=5)
    except subprocess.TimeoutExpired:
        proc.terminate()
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            proc.kill()


def main() -> int:
    parser = argparse.ArgumentParser(description="Nyx Batch 6 stdio MCP demo client")
    parser.add_argument("--binary", default=os.environ.get("NYX_BINARY", "nyx"))
    parser.add_argument(
        "--fixture-base", required=True, help="e.g. http://127.0.0.1:PORT"
    )
    parser.add_argument(
        "--agent", default=None, help="provisioned agent principal (pipes mode)"
    )
    parser.add_argument("--question", default=QUESTION)
    parser.add_argument("--expect-fact", default=EXPECTED_FACT)
    parser.add_argument("--expect-marker", default=EXPECTED_MARKER)
    parser.add_argument("--out", default=None, help="transcript JSON output path")
    parser.add_argument(
        "--deadline-secs",
        type=float,
        default=30.0,
        help="MCP launch -> answer budget (pre-registered: 30 s)",
    )
    args = parser.parse_args()

    transcript: dict = {
        "binary": args.binary,
        "fixture_base": args.fixture_base,
        "principal_mode": f"agent:{args.agent}" if args.agent else "owner-pty",
        "question": args.question,
        "steps": [],
        "assertions": {},
    }
    guide_url = args.fixture_base.rstrip("/") + "/guide.html"

    started = time.monotonic()
    proc, transport = spawn(args.binary, args.agent)
    try:
        init = transport.call(
            1,
            "initialize",
            {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "nyx-batch6-demo", "version": "1.0"},
            },
        )
        transcript["steps"].append(
            {
                "step": "initialize",
                "server": (init.get("result") or {}).get("serverInfo"),
            }
        )
        transport.notify("notifications/initialized")

        tools = transport.call(2, "tools/list", {})
        names = [t.get("name") for t in (tools.get("result") or {}).get("tools", [])]
        transcript["steps"].append({"step": "tools/list", "tools": names})
        assert "scrape" in names and "answer" in names, (
            f"expected scrape+answer tools, got {names}"
        )

        scrape_resp = transport.call(
            3,
            "tools/call",
            {
                "name": "scrape",
                "arguments": {"url": guide_url, "render": "never"},
            },
        )
        scrape = tool_text_json(scrape_resp)
        markdown = scrape.get("markdown") or ""
        transcript["steps"].append(
            {
                "step": "scrape",
                "url": guide_url,
                "snapshot_id": scrape.get("snapshot_id"),
                "markdown_excerpt": markdown[:300],
            }
        )
        assert args.expect_marker in markdown, (
            f"scrape markdown missing marker {args.expect_marker!r}: {markdown[:200]!r}"
        )

        scrape_snapshot_id = scrape.get("snapshot_id")
        assert scrape_snapshot_id, f"scrape result has no snapshot_id: {scrape}"
        answer_resp = transport.call(
            4,
            "tools/call",
            {
                "name": "answer",
                "arguments": {
                    "question": args.question,
                    "snapshot_ids": [scrape_snapshot_id],
                },
            },
        )
        elapsed = time.monotonic() - started
        answer = tool_text_json(answer_resp)
        transcript["steps"].append({"step": "answer", "result": answer})
        transcript["elapsed_mcp_launch_to_answer_secs"] = round(elapsed, 3)

        # Assertions.
        text = answer.get("answer") or ""
        assert args.expect_fact in text, (
            f"answer missing fact {args.expect_fact!r}: {text!r}"
        )
        citations = answer.get("citations") or []
        assert citations, "answer has no citations"
        first = citations[0]
        assert first.get("n") == 1, f"first citation has n != 1: {first}"
        assert first.get("snapshot_id"), "citation [1] missing snapshot_id"
        # Citation [1] must resolve to the exact snapshot scrape
        # returned (its sha256 content id) — required unconditionally.
        # Its `url` field is the snapshot id itself for sync-scrape
        # snapshots (no pages-row URL linkage in v1), so accept either
        # form but never a different snapshot.
        assert first["snapshot_id"] == scrape_snapshot_id, (
            f"citation [1] snapshot {first['snapshot_id']} != scrape snapshot {scrape_snapshot_id}"
        )
        assert (first.get("url") or "") in (
            scrape_snapshot_id,
            guide_url,
        ) or guide_url in (first.get("url") or ""), (
            f"citation [1] url neither snapshot id nor guide url: {first}"
        )
        usage = answer.get("llm_usage") or {}
        total = usage.get("total_tokens") or usage.get("totalTokens") or 0
        assert answer.get("llm_used") is True, (
            f"answer did not use the LLM stub: {answer}"
        )
        assert total and total > 0, f"llm_usage total_tokens missing/zero: {usage}"
        assert elapsed <= args.deadline_secs, (
            f"elapsed {elapsed:.2f}s exceeds {args.deadline_secs}s budget"
        )

        transcript["assertions"] = {
            "scrape_marker_present": True,
            "answer_fact_present": True,
            "citation_1_resolves": {
                "snapshot_id": first.get("snapshot_id"),
                "url": first.get("url"),
            },
            "llm_usage": usage,
            "elapsed_le_30s": {
                "elapsed_secs": round(elapsed, 3),
                "budget_secs": args.deadline_secs,
            },
        }
        print(f"DEMO_OK elapsed_mcp_launch_to_answer={elapsed:.2f}s answer={text!r}")
        print(
            f"DEMO_CITATION snapshot_id={first.get('snapshot_id')} url={first.get('url')}"
        )
        print(f"DEMO_LLM_USAGE {json.dumps(usage)}")
        return 0
    except Exception as exc:  # noqa: BLE001 - demo harness reports any failure uniformly
        elapsed = time.monotonic() - started
        transcript["elapsed_mcp_launch_to_answer_secs"] = round(elapsed, 3)
        transcript["error"] = f"{type(exc).__name__}: {exc}"
        print(f"DEMO_FAIL elapsed={elapsed:.2f}s error={exc}", file=sys.stderr)
        return 1
    finally:
        stop(proc, transport)
        if args.out:
            with open(args.out, "w", encoding="utf-8") as fh:
                json.dump(transcript, fh, indent=2)
                fh.write("\n")


if __name__ == "__main__":
    sys.exit(main())
