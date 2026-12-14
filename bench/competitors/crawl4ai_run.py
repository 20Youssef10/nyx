#!/usr/bin/env python3
"""Competitor runner: Crawl4AI OSS over the NyxBench manifest URLs.

Produces the JSONL the `nyx-bench compete` suite consumes — one
``{"url": ..., "markdown": ..., "error": ...}`` object per line.
``error`` is empty on success; on failure ``markdown`` is empty and
``error`` carries the message (the scorer counts it as 0.0, symmetric
with Nyx-side failures, bench-v0-plan §3.5).

Pinned version (procedure per bench-v0-plan §3.5): probed against the
PyPI JSON API on 2026-12-14 — latest stable ``crawl4ai`` was 0.9.6
(requires Python >= 3.10). Pinned exactly in
``bench/competitors/requirements.txt``; never float to latest. A pin
bump is a deliberate PR that re-runs the comparison.

Install (once, in a venv):

    python3 -m venv .venv && . .venv/bin/activate
    pip install crawl4ai==0.9.6
    crawl4ai-setup          # installs the Playwright Chromium browser, once
                            # (upstream README: `pip install -U crawl4ai
                            # crawl4ai-setup  # installs the browser, once`)

Run (fixture server must be serving bench/corpora/fixture-site):

    python3 bench/fixture-server/server.py &
    python3 bench/competitors/crawl4ai_run.py \\
        --base http://127.0.0.1:<port> \\
        --manifest bench/corpora/manifest.json \\
        --out bench/results/competitor.jsonl

Then score the pair with the shared scorer:

    nyx-bench compete --competitor-jsonl bench/results/competitor.jsonl \\
        --manifest bench/corpora/manifest.json \\
        --base http://127.0.0.1:<port> --out bench/results/compete

API shape verified against the 0.9.6 PyPI README (2026-12-14):
``async with AsyncWebCrawler() as crawler: result = await
crawler.arun(url=...)`` with ``result.markdown`` carrying the content.
Markdown extraction below is defensive across the 0.9.x result shapes
(fit/raw markdown attributes), preferring the fit (cleaned) markdown
to mirror Nyx's main-content extraction.
"""

from __future__ import annotations

import argparse
import asyncio
import json
import sys
from pathlib import Path

CRAWL4AI_PIN = "0.9.6"


def markdown_of(result: object) -> str:
    md = getattr(result, "markdown", "")
    if isinstance(md, str):
        return md
    for attr in ("fit_markdown", "raw_markdown", "markdown_with_citations", "raw"):
        value = getattr(md, attr, None)
        if isinstance(value, str) and value:
            return value
    return str(md or "")


async def run(base: str, manifest_path: Path, out_path: Path, limit: int | None) -> int:
    try:
        from crawl4ai import AsyncWebCrawler
    except ImportError as exc:  # pragma: no cover - environment dependent
        print(
            f"crawl4ai is not installed ({exc}). Install the pin:\n"
            f"  pip install crawl4ai=={CRAWL4AI_PIN}\n"
            "  crawl4ai-setup   # one-time browser install",
            file=sys.stderr,
        )
        return 2

    manifest = json.loads(manifest_path.read_text())
    urls = [
        f"{base.rstrip('/')}/{page['path'].lstrip('/')}"
        for page in manifest.get("pages", [])
        if page.get("expected") == "scored"
    ]
    if limit is not None:
        urls = urls[:limit]

    out_path.parent.mkdir(parents=True, exist_ok=True)
    with out_path.open("w") as fh:
        async with AsyncWebCrawler() as crawler:
            for url in urls:
                row: dict[str, str] = {"url": url, "markdown": "", "error": ""}
                try:
                    result = await crawler.arun(url=url)
                    if getattr(result, "success", True) is False:
                        row["error"] = str(
                            getattr(result, "error_message", "") or "crawl failed"
                        )
                    else:
                        row["markdown"] = markdown_of(result)
                except Exception as exc:  # per-URL failure stays a scored row
                    row["error"] = f"{type(exc).__name__}: {exc}"
                fh.write(json.dumps(row) + "\n")
                fh.flush()
                print(f"crawl4ai: {url} -> {'error' if row['error'] else 'ok'}")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--base",
        required=True,
        help="fixture server base, e.g. http://127.0.0.1:PORT",
    )
    parser.add_argument(
        "--manifest", required=True, help="path to bench/corpora/manifest.json"
    )
    parser.add_argument("--out", required=True, help="output JSONL path")
    parser.add_argument(
        "--limit",
        type=int,
        default=None,
        help="only crawl the first N scored pages",
    )
    args = parser.parse_args()
    return asyncio.run(run(args.base, Path(args.manifest), Path(args.out), args.limit))


if __name__ == "__main__":
    raise SystemExit(main())
