#!/usr/bin/env python3
"""Deterministic OpenAI-compatible STUB LLM server for the Batch 6 demo.

*** THIS IS A STUB. It is not a model. ***

It exists only so the hermetic CI demo leg can exercise Nyx's real
`answer` pipeline (retrieval, untrusted-delimited prompt assembly,
citation validation, llm_usage accounting) end to end without any
external LLM endpoint. It answers from the delimited page content in
the prompt using fixed keyword rules over the committed demo fixture
facts, and reports deterministic usage numbers. Nothing here calls a
network beyond loopback, and nothing here should be mistaken for
model behaviour.

Wire shape (matches crates/nyx-llm OpenAiCompatProvider):
POST /v1/chat/completions  {model, messages:[{role,content}]}
  -> {model, choices:[{message:{role:"assistant",content}, finish_reason}],
      usage:{prompt_tokens, completion_tokens, total_tokens}}
The first stdout line is ``NYX_STUB_LLM_PORT=<n>``; GET /healthz -> ok.
An optional positional port argument pins the port.
"""

from __future__ import annotations

import http.server
import json
import re
import sys

# Fixed keyword rules over the committed fixture facts. Each rule:
# (needles that must appear in the prompt text, answer text with [1]).
RULES: list[tuple[list[str], str]] = [
    (
        ["no build step", "build"],
        "The guide says the fixture needs no build step[1].",
    ),
    (
        ["loopback"],
        "The guide says the fixture is served over loopback only[1].",
    ),
    (
        ["citation", "resolves"],
        "The API reference says every factual claim carries a citation that resolves to a retrieved snapshot[1].",
    ),
]


def answer_for(prompt_text: str) -> str:
    lowered = prompt_text.lower()
    for needles, answer in RULES:
        if all(needle in lowered for needle in needles):
            return answer
    # Deterministic fallback: echo the refusal floor text without a
    # citation. Nyx's own refusal/validation path handles it honestly.
    return "Not found in these pages."


def word_count(text: str) -> int:
    return len(re.findall(r"\S+", text))


class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    server_version = "NyxStubLLM/1.0 (STUB)"

    def log_message(self, format: str, *args: object) -> None:  # noqa: A002
        sys.stderr.write("stub-llm: %s\n" % (format % args))

    def _send_json(self, status: int, payload: dict) -> None:
        body = json.dumps(payload).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self) -> None:  # noqa: N802 (stdlib name)
        if self.path == "/healthz":
            self._send_json(200, {"stub": True, "status": "ok"})
        else:
            self._send_json(404, {"error": "not found"})

    def do_POST(self) -> None:  # noqa: N802 (stdlib name)
        if self.path not in ("/v1/chat/completions", "/chat/completions"):
            self._send_json(404, {"error": "not found"})
            return
        length = int(self.headers.get("Content-Length") or 0)
        raw = self.rfile.read(length) if length else b"{}"
        try:
            request = json.loads(raw.decode("utf-8"))
        except (ValueError, UnicodeDecodeError):
            self._send_json(400, {"error": "invalid json"})
            return
        messages = request.get("messages") or []
        prompt_text = "\n".join(str(m.get("content", "")) for m in messages)
        system = request.get("system") or ""
        answer = answer_for(prompt_text)
        prompt_tokens = max(1, word_count(system + "\n" + prompt_text))
        completion_tokens = max(1, word_count(answer))
        self._send_json(
            200,
            {
                "model": request.get("model") or "nyx-stub-llm",
                "choices": [
                    {
                        "message": {"role": "assistant", "content": answer},
                        "finish_reason": "stop",
                    }
                ],
                "usage": {
                    "prompt_tokens": prompt_tokens,
                    "completion_tokens": completion_tokens,
                    "total_tokens": prompt_tokens + completion_tokens,
                },
            },
        )


def main() -> None:
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 0
    server = http.server.ThreadingHTTPServer(("127.0.0.1", port), Handler)
    server.daemon_threads = True
    actual = server.server_address[1]
    print(f"NYX_STUB_LLM_PORT={actual}", flush=True)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass


if __name__ == "__main__":
    main()
