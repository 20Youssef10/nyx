"""Nyx Python SDK (Phase 0 stub).

Binary discovery (locked, api-spec §6): `$NYX_BINARY`, else `nyx` on
PATH, else remote-only (a `Nyx(url=...)` talks to `nyx serve`). No binary
is bundled into this package in v1, and the SDK never touches the
database directly.
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
from collections.abc import Mapping

__all__ = ["Nyx", "NyxNotConfiguredError", "find_binary"]
__version__ = "0.1.0"


class NyxNotConfiguredError(RuntimeError):
    """Raised when an operation needs a local binary or remote URL that
    has not been configured. Mirrors the engine's
    ``configuration_required`` error discipline: fail loudly, say how to
    fix it."""


def find_binary(environ: Mapping[str, str] | None = None) -> str | None:
    """Locate the `nyx` binary: `$NYX_BINARY` wins, then PATH."""
    env = os.environ if environ is None else environ
    override = env.get("NYX_BINARY")
    if override:
        return override
    return shutil.which("nyx")


class Nyx:
    """Synchronous Phase 0 client. Async + generated models land in
    Phase 2 (api-spec §6); the discovery contract above is the locked part.
    """

    def __init__(self, url: str | None = None, key: str | None = None) -> None:
        self._url = url
        self._key = key
        self._binary = find_binary()

    @property
    def binary(self) -> str | None:
        return self._binary

    def scrape(self, url: str, **options: object) -> dict:
        """Scrape one URL.

        Remote mode (`Nyx(url=...)`) is implemented against REST in
        Phase 2. Phase 0 delegates to the local binary's `scrape --json`
        projection (Spike S2) when one is discoverable.
        """
        if self._url is not None:
            raise NyxNotConfiguredError(
                "remote mode requires a running `nyx serve` (Phase 2); "
                "pass no url to use the local binary, or set NYX_BINARY"
            )
        if self._binary is None:
            raise NyxNotConfiguredError(
                "no `nyx` binary found: set NYX_BINARY or put `nyx` on PATH "
                "(v1 does not bundle a binary)"
            )
        cmd = [self._binary, "scrape", url, "--json"]
        completed = subprocess.run(cmd, capture_output=True, text=True, check=False)
        if completed.returncode != 0:
            raise NyxNotConfiguredError(
                f"`nyx scrape` failed (exit {completed.returncode}): "
                f"{completed.stderr.strip()}"
            )
        result: dict = json.loads(completed.stdout)
        return result
