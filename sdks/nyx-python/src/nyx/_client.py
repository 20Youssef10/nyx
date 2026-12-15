"""Nyx Python SDK clients (Phase 2 Batch 6, api-spec §6).

Sync `Nyx` and async `AsyncNyx` over REST (httpx), plus:

- embedded launcher (`Nyx.embedded()` / `AsyncNyx.embedded()`, and
  bare `Nyx()` / `AsyncNyx()` with no URL auto-starting on first use
  or context entry): spawns `nyx serve` on a free loopback port with
  `NYX_DB` pointing at an isolated store, waits for `/healthz`
  (30 s deadline, stderr tail surfaced on failure), and terminates
  only the child it spawned (SIGTERM → SIGKILL). Remote mode
  (`Nyx(url=..., key=...)`) never touches a local binary. No binary
  is bundled (locked decision); discovery is `NYX_BINARY` → PATH.
- §8 error mapping to `NyxApiError` (`NyxConfigurationRequiredError`
  for `configuration_required`), with bounded retries + jitter on
  retryable/transport failures.
- SSE job-event streaming (`job.events()`), webhook HMAC helpers.

Return-shape decision (documented per Batch 6 brief): `scrape()`
returns the generated `ScrapeResult` dataclass (nested dataclasses
for links/metadata/usage/extract); every other operation returns
plain JSON values (dicts/lists as decoded). `crawl.start()` and the
batch/export submit calls return a JobHandle (`JobHandle` /
`AsyncJobHandle`) wrapping the submitted job id.

REST schedules/principals/recall (`schedules`, `principals`,
`recall` namespaces) target the api-spec §3.5 paths, which the
current `nyx serve` router does not yet expose (they exist on the
MCP/CLI surfaces); against today's server they surface the server's
404 as `NyxApiError(not_found)` rather than hiding the gap.
"""

from __future__ import annotations

import asyncio
import hashlib
import hmac
import json
import os
import random
import shutil
import socket
import subprocess
import tempfile
import time
from collections.abc import AsyncIterator, Iterator, Mapping
from dataclasses import MISSING, fields
from pathlib import Path
from typing import Any
from urllib.parse import quote

import httpx

from .models import (
    ExtractResultData,
    LinksInfo,
    PageMetadata,
    Provenance,
    ScrapeResult,
    Usage,
)

__all__ = [
    "AsyncJobHandle",
    "AsyncNyx",
    "JobHandle",
    "Nyx",
    "NyxApiError",
    "NyxConfigurationRequiredError",
    "NyxNotConfiguredError",
    "find_binary",
    "verify_webhook_signature",
    "webhook_signature_header",
]

_TERMINAL_STATES = {"completed", "failed", "canceled"}
_RETRY_STATUSES = {429, 500, 502, 503, 504}


class NyxNotConfiguredError(RuntimeError):
    """Raised when an operation needs a local binary or remote URL that
    has not been configured. Mirrors the engine's
    ``configuration_required`` error discipline: fail loudly, say how to
    fix it."""


class NyxApiError(Exception):
    """A §8 error response from the server, carrying its fields."""

    def __init__(
        self,
        code: str,
        message: str,
        *,
        status: int | None = None,
        hint: str | None = None,
        op: str | None = None,
        request_id: str | None = None,
        retryable: bool = False,
    ) -> None:
        super().__init__(message)
        self.code = code
        self.message = message
        self.status = status
        self.hint = hint
        self.op = op
        self.request_id = request_id
        self.retryable = retryable

    @property
    def is_configuration_required(self) -> bool:
        return self.code == "configuration_required"

    def __repr__(self) -> str:  # pragma: no cover - debugging aid
        return (
            f"NyxApiError(code={self.code!r}, status={self.status!r}, "
            f"message={self.message!r}, hint={self.hint!r})"
        )


class NyxConfigurationRequiredError(NyxApiError):
    """`configuration_required` (503): the server op is advertised but
    not configured/enabled (e.g. answer/search/session surfaces)."""


def _api_error_from_response(resp: httpx.Response) -> NyxApiError:
    err: dict[str, Any] = {}
    try:
        body = resp.json()
    except Exception:
        body = None
    if isinstance(body, dict) and isinstance(body.get("error"), dict):
        err = body["error"]
    code = str(err.get("code") or "internal")
    message = str(err.get("message") or f"HTTP {resp.status_code}")
    cls = (
        NyxConfigurationRequiredError
        if code == "configuration_required"
        else NyxApiError
    )
    return cls(
        code,
        message,
        status=err.get("status") or resp.status_code,
        hint=err.get("hint"),
        op=err.get("op"),
        request_id=err.get("request_id"),
        retryable=bool(err.get("retryable")),
    )


def find_binary(environ: Mapping[str, str] | None = None) -> str | None:
    """Locate the `nyx` binary: `$NYX_BINARY` wins, then PATH."""
    env = os.environ if environ is None else environ
    override = env.get("NYX_BINARY")
    if override:
        return override
    return shutil.which("nyx")


def webhook_signature_header(payload: bytes, secret: str) -> str:
    """Build the `X-Nyx-Signature: sha256=<hex>` header value."""
    digest = hmac.new(secret.encode("utf-8"), payload, hashlib.sha256).hexdigest()
    return f"sha256={digest}"


def verify_webhook_signature(payload: bytes, secret: str, header: str) -> bool:
    """Verify a webhook signature header (`sha256=<hex>`; a bare hex
    digest is also accepted). Timing-safe comparison."""
    expected = hmac.new(secret.encode("utf-8"), payload, hashlib.sha256).hexdigest()
    candidate = header.strip()
    if candidate.startswith("sha256="):
        candidate = candidate[len("sha256=") :]
    return hmac.compare_digest(candidate, expected)


class _SseParser:
    """Incremental text/event-stream parser (shared sync/async)."""

    def __init__(self) -> None:
        self._event = "message"
        self._data: list[str] = []
        self._id: str | None = None

    def feed(self, raw: str) -> dict[str, Any] | None:
        line = raw.rstrip("\r\n")
        if line == "":
            return self._flush()
        if line.startswith(":"):
            return None  # heartbeat comment
        if line.startswith("event:"):
            self._event = line[len("event:") :].strip()
        elif line.startswith("data:"):
            value = line[len("data:") :]
            if value.startswith(" "):
                value = value[1:]
            self._data.append(value)
        elif line.startswith("id:"):
            self._id = line[len("id:") :].strip()
        return None

    def _flush(self) -> dict[str, Any] | None:
        if not self._data and self._event == "message" and self._id is None:
            return None
        text = "\n".join(self._data)
        try:
            data: Any = json.loads(text) if text else None
        except Exception:
            data = text
        ev: dict[str, Any] = {"event": self._event, "data": data}
        if self._id is not None:
            ev["id"] = self._id
        self._event = "message"
        self._data = []
        self._id = None
        return ev

    def flush(self) -> dict[str, Any] | None:
        return self._flush()


def _default_for(annotation: Any) -> Any:
    text = str(annotation)
    if "bool" in text:
        return False
    if "int" in text:
        return 0
    if "float" in text:
        return 0.0
    if "str" in text:
        return ""
    return None


def _build(cls: Any, data: Mapping[str, Any] | None) -> Any:
    """Construct a generated dataclass from a JSON object, tolerating
    missing optional server fields and ignoring unknown keys."""
    data = data or {}
    kwargs: dict[str, Any] = {}
    for f in fields(cls):
        if f.name in data:
            kwargs[f.name] = data[f.name]
        elif f.default is MISSING and f.default_factory is MISSING:  # type: ignore[attr-defined]
            kwargs[f.name] = _default_for(f.type)
    return cls(**kwargs)


def _scrape_result(data: Mapping[str, Any]) -> ScrapeResult:
    kwargs: dict[str, Any] = {}
    for f in fields(ScrapeResult):
        if f.name not in data:
            if f.default is MISSING and f.default_factory is MISSING:  # type: ignore[attr-defined]
                kwargs[f.name] = _default_for(f.type)
            continue
        value = data[f.name]
        if f.name == "links" and isinstance(value, Mapping):
            value = _build(LinksInfo, value)
        elif f.name == "metadata" and isinstance(value, Mapping):
            value = _build(PageMetadata, value)
        elif f.name == "usage" and isinstance(value, Mapping):
            value = _build(Usage, value)
        elif f.name == "extract" and isinstance(value, Mapping):
            inner = dict(value)
            prov = inner.get("provenance")
            if isinstance(prov, Mapping):
                inner["provenance"] = _build(Provenance, prov)
            value = _build(ExtractResultData, inner)
        kwargs[f.name] = value
    return ScrapeResult(**kwargs)


def _free_loopback_port() -> int:
    """Pick a free loopback port (bind 0 then release; the small
    reserve/release race is inherent and documented — bind failures
    surface as an actionable launcher error)."""
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.bind(("127.0.0.1", 0))
        return int(sock.getsockname()[1])


class _EmbeddedServer:
    """A spawned `nyx serve` child owned by an SDK client."""

    def __init__(self, binary: str, db_path: Path, port: int) -> None:
        self.binary = binary
        self.db_path = db_path
        self.port = port
        self.url = f"http://127.0.0.1:{port}"
        self._proc: subprocess.Popen[Any] | None = None
        self._log_file: Any = None
        self._owns_dir = False

    @classmethod
    def start(
        cls, db_path: str | Path | None = None, port: int = 0
    ) -> "_EmbeddedServer":
        binary = find_binary()
        if binary is None:
            raise NyxNotConfiguredError(
                "no `nyx` binary found: set NYX_BINARY or put `nyx` on PATH "
                "(v1 does not bundle a binary)"
            )
        if db_path is None:
            tmpdir = Path(tempfile.mkdtemp(prefix="nyx-sdk-"))
            db = tmpdir / "nyx.db"
            owns_dir = True
        else:
            db = Path(db_path)
            tmpdir = db.parent
            owns_dir = False
        db.parent.mkdir(parents=True, exist_ok=True)
        chosen = port if port else _free_loopback_port()
        server = cls(binary, db, chosen)
        server._owns_dir = owns_dir
        log_path = tmpdir / "nyx-serve.log"
        server._log_file = open(log_path, "wb")  # noqa: SIM115 - kept for proc lifetime
        env = dict(os.environ)
        env["NYX_DB"] = str(db)
        try:
            server._proc = subprocess.Popen(
                [binary, "serve", "--addr", f"127.0.0.1:{chosen}"],
                env=env,
                stdout=subprocess.DEVNULL,
                stderr=server._log_file,
            )
        except OSError as exc:
            server._close_log()
            raise NyxNotConfiguredError(
                f"failed to spawn `{binary} serve`: {exc} "
                "(check NYX_BINARY/PATH; v1 does not bundle a binary)"
            ) from exc
        deadline = time.monotonic() + 30.0
        last_exc: Exception | None = None
        while time.monotonic() < deadline:
            if server._proc.poll() is not None:
                break
            try:
                resp = httpx.get(f"{server.url}/healthz", timeout=2.0)
                if resp.status_code == 200:
                    return server
            except Exception as exc:  # not up yet
                last_exc = exc
            time.sleep(0.1)
        tail = server._log_tail()
        server.stop()
        raise NyxNotConfiguredError(
            f"`nyx serve` did not become healthy on {server.url} within 30s "
            f"(binary: {binary}, db: {db}"
            + (f"; last probe error: {last_exc}" if last_exc else "")
            + (f"; serve log tail:\n{tail}" if tail else "")
            + ")"
        )

    def _log_tail(self, limit: int = 2000) -> str:
        try:
            if self._log_file is not None:
                self._log_file.flush()
            path = self.db_path.parent / "nyx-serve.log"
            text = path.read_text(errors="replace")
            return text[-limit:]
        except Exception:
            return ""

    def _close_log(self) -> None:
        try:
            if self._log_file is not None:
                self._log_file.close()
        except Exception:
            pass
        self._log_file = None

    def stop(self) -> None:
        proc = self._proc
        if proc is not None:
            if proc.poll() is None:
                proc.terminate()
                try:
                    proc.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    try:
                        proc.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        pass
            self._proc = None
        self._close_log()
        if self._owns_dir:
            shutil.rmtree(self.db_path.parent, ignore_errors=True)


def _drop_none(body: dict[str, Any]) -> dict[str, Any]:
    return {k: v for k, v in body.items() if v is not None}


def _params(params: Mapping[str, Any] | None) -> dict[str, Any] | None:
    if not params:
        return None
    cleaned = {k: v for k, v in params.items() if v is not None}
    return cleaned or None


def _q(value: Any) -> str:
    return quote(str(value), safe="")


def _started_from_crawl_started(data: Any, client: Any, handle_cls: Any) -> Any:
    job = data.get("job") if isinstance(data, dict) else None
    job_id = (job or {}).get("id") if isinstance(job, dict) else None
    if job_id is None:
        raise NyxApiError(
            "internal", f"unexpected submit response: {data!r}", status=200
        )
    return handle_cls(client, job_id, job)


class JobHandle:
    """Handle for a submitted job (sync client)."""

    def __init__(
        self, client: "Nyx", job_id: str, initial: dict[str, Any] | None = None
    ) -> None:
        self._client = client
        self.id = job_id
        self._initial = initial or {}

    def status(self) -> dict[str, Any]:
        return self._client._request_json("GET", f"/v1/jobs/{_q(self.id)}")

    def wait(self, timeout: float = 120.0, interval: float = 0.25) -> dict[str, Any]:
        return self._client.wait_for_job(self.id, timeout=timeout, interval=interval)

    def cancel(self) -> dict[str, Any]:
        return self._client.jobs.cancel(self.id)

    def events(self, after_seq: int = 0) -> Iterator[dict[str, Any]]:
        yield from self._client.job_events(self.id, after_seq=after_seq)

    def __repr__(self) -> str:  # pragma: no cover - debugging aid
        return f"JobHandle({self.id!r})"


class AsyncJobHandle:
    """Handle for a submitted job (async client)."""

    def __init__(
        self, client: "AsyncNyx", job_id: str, initial: dict[str, Any] | None = None
    ) -> None:
        self._client = client
        self.id = job_id
        self._initial = initial or {}

    async def status(self) -> dict[str, Any]:
        return await self._client._request_json("GET", f"/v1/jobs/{_q(self.id)}")

    async def wait(
        self, timeout: float = 120.0, interval: float = 0.25
    ) -> dict[str, Any]:
        return await self._client.wait_for_job(
            self.id, timeout=timeout, interval=interval
        )

    async def cancel(self) -> dict[str, Any]:
        return await self._client.jobs.cancel(self.id)

    async def events(self, after_seq: int = 0) -> AsyncIterator[dict[str, Any]]:
        async for ev in self._client.job_events(self.id, after_seq=after_seq):
            yield ev

    def __repr__(self) -> str:  # pragma: no cover - debugging aid
        return f"AsyncJobHandle({self.id!r})"


class _CrawlNS:
    def __init__(self, client: "Nyx") -> None:
        self._client = client

    def start(self, seeds: str | list[str], **spec: Any) -> JobHandle:
        seed_list = [seeds] if isinstance(seeds, str) else list(seeds)
        body: dict[str, Any] = {"spec": _drop_none({"seeds": seed_list, **spec})}
        if spec.get("schedule") is not None:
            body["schedule"] = spec.pop("schedule")
            body["spec"] = _drop_none({"seeds": seed_list, **spec})
        data = self._client._request_json("POST", "/v1/crawl", json_body=body)
        return _started_from_crawl_started(data, self._client, JobHandle)


class _JobsNS:
    def __init__(self, client: "Nyx") -> None:
        self._client = client

    def get(self, job_id: str) -> dict[str, Any]:
        return self._client._request_json("GET", f"/v1/jobs/{_q(job_id)}")

    def list(
        self,
        status: str | None = None,
        op: str | None = None,
        limit: int | None = None,
        cursor: str | None = None,
    ) -> Any:
        return self._client._request_json(
            "GET",
            "/v1/jobs",
            params=_params(
                {"status": status, "op": op, "limit": limit, "cursor": cursor}
            ),
        )

    def cancel(self, job_id: str) -> dict[str, Any]:
        return self._client._request_json(
            "POST", f"/v1/jobs/{_q(job_id)}/cancel", json_body={}
        )

    def events(self, job_id: str, after_seq: int = 0) -> Iterator[dict[str, Any]]:
        yield from self._client.job_events(job_id, after_seq=after_seq)

    def wait(
        self, job_id: str, timeout: float = 120.0, interval: float = 0.25
    ) -> dict[str, Any]:
        return self._client.wait_for_job(job_id, timeout=timeout, interval=interval)

    def artifact(self, job_id: str) -> bytes:
        return self._client._request_bytes("GET", f"/v1/jobs/{_q(job_id)}/artifact")


class _DatasetHandle:
    def __init__(self, client: "Nyx", dataset_id: str) -> None:
        self._client = client
        self.id = dataset_id

    def get(self) -> dict[str, Any]:
        return self._client.datasets.get(self.id)

    def items(
        self, limit: int | None = None, cursor: str | None = None
    ) -> dict[str, Any]:
        return self._client.datasets.items(self.id, limit=limit, cursor=cursor)

    def export(self, format: str = "jsonl") -> JobHandle:
        return self._client.datasets.export(self.id, format=format)

    def reprocess(self, **kw: Any) -> JobHandle:
        return self._client.datasets.reprocess(self.id, **kw)


class _DatasetsNS:
    def __init__(self, client: "Nyx") -> None:
        self._client = client

    def list(self) -> Any:
        return self._client._request_json("GET", "/v1/datasets")

    def get(self, dataset_id: str) -> dict[str, Any]:
        return self._client._request_json("GET", f"/v1/datasets/{_q(dataset_id)}")

    def items(
        self, dataset_id: str, limit: int | None = None, cursor: str | None = None
    ) -> dict[str, Any]:
        resp = self._client._request(
            "GET",
            f"/v1/datasets/{_q(dataset_id)}/items",
            params=_params({"limit": limit, "cursor": cursor}),
        )
        data = [json.loads(line) for line in resp.text.splitlines() if line.strip()]
        return {"data": data, "next_cursor": resp.headers.get("x-next-cursor")}

    def export(self, dataset_id: str, format: str = "jsonl") -> JobHandle:
        data = self._client._request_json(
            "POST",
            f"/v1/datasets/{_q(dataset_id)}/export",
            json_body={"format": format},
        )
        return _started_from_crawl_started(data, self._client, JobHandle)

    def reprocess(self, dataset_id: str, **kw: Any) -> JobHandle:
        data = self._client._request_json(
            "POST",
            f"/v1/datasets/{_q(dataset_id)}/reprocess",
            json_body=_drop_none(kw),
        )
        return _started_from_crawl_started(data, self._client, JobHandle)


class _MonitorsNS:
    def __init__(self, client: "Nyx") -> None:
        self._client = client

    def create(
        self,
        targets: list[str],
        threshold: int | None = None,
        webhook_id: str | None = None,
        **kw: Any,
    ) -> Any:
        body = _drop_none(
            {
                "targets": list(targets),
                "threshold": threshold,
                "webhook_id": webhook_id,
                **kw,
            }
        )
        return self._client._request_json("POST", "/v1/monitors", json_body=body)

    def list(self) -> Any:
        return self._client._request_json("GET", "/v1/monitors")

    def diffs(
        self, monitor_id: str, limit: int | None = None, cursor: str | None = None
    ) -> Any:
        return self._client._request_json(
            "GET",
            f"/v1/monitors/{_q(monitor_id)}/diffs",
            params=_params({"limit": limit, "cursor": cursor}),
        )


class _WebhooksNS:
    def __init__(self, client: "Nyx") -> None:
        self._client = client

    def create(self, url: str, secret: str, events: list[str] | None = None) -> Any:
        body = _drop_none({"url": url, "secret": secret, "events": events})
        return self._client._request_json("POST", "/v1/webhooks", json_body=body)

    def list(self) -> Any:
        return self._client._request_json("GET", "/v1/webhooks")

    def delete(self, webhook_id: str) -> Any:
        return self._client._request_json("DELETE", f"/v1/webhooks/{_q(webhook_id)}")


class _SchedulesNS:
    """Spec §3.5 schedule endpoints (server router pending; see module docs)."""

    def __init__(self, client: "Nyx") -> None:
        self._client = client

    def create(self, payload: Mapping[str, Any]) -> Any:
        return self._client._request_json(
            "POST", "/v1/schedules", json_body=dict(payload)
        )

    def list(self) -> Any:
        return self._client._request_json("GET", "/v1/schedules")

    def delete(self, schedule_id: str) -> Any:
        return self._client._request_json("DELETE", f"/v1/schedules/{_q(schedule_id)}")


class _PrincipalsNS:
    """Spec §3.5 principal endpoints (server router pending; see module docs)."""

    def __init__(self, client: "Nyx") -> None:
        self._client = client

    def list(self) -> Any:
        return self._client._request_json("GET", "/v1/principals")

    def create(self, payload: Mapping[str, Any]) -> Any:
        return self._client._request_json(
            "POST", "/v1/principals", json_body=dict(payload)
        )

    def revoke(self, principal_id: str) -> Any:
        return self._client._request_json(
            "DELETE", f"/v1/principals/{_q(principal_id)}"
        )


class _SyncEmbeddedCtx:
    def __init__(self, db_path: str | Path | None, port: int) -> None:
        self._db_path = db_path
        self._port = port
        self._server: _EmbeddedServer | None = None
        self._client: Nyx | None = None

    def __enter__(self) -> "Nyx":
        self._server = _EmbeddedServer.start(self._db_path, self._port)
        self._client = Nyx(url=self._server.url)
        self._client._external_server = self._server
        return self._client

    def __exit__(self, *exc: Any) -> None:
        if self._client is not None:
            self._client.close()
        if self._server is not None:
            self._server.stop()


class Nyx:
    """Synchronous REST client.

    `Nyx(url=..., key=...)` talks to a remote `nyx serve`.
    `Nyx()` (no url) auto-starts an embedded serve on first use or
    `with`-entry; `Nyx.embedded(db_path=..., port=...)` is the
    explicit form. See module docstring for return shapes.
    """

    def __init__(
        self,
        url: str | None = None,
        key: str | None = None,
        *,
        timeout: float = 30.0,
        max_retries: int = 3,
        retry_backoff_s: float = 0.1,
        transport: httpx.BaseTransport | None = None,
    ) -> None:
        self._url = url.rstrip("/") if url else None
        self._key = key
        self._timeout = timeout
        self._max_retries = max_retries
        self._retry_backoff_s = retry_backoff_s
        self._transport = transport
        self._http: httpx.Client | None = None
        self._embedded: _EmbeddedServer | None = None
        self._external_server: _EmbeddedServer | None = None

    @property
    def binary(self) -> str | None:
        return find_binary()

    @property
    def url(self) -> str | None:
        return self._url

    @classmethod
    def embedded(
        cls, db_path: str | Path | None = None, port: int = 0
    ) -> _SyncEmbeddedCtx:
        """Context manager spawning an embedded `nyx serve` (see module docs)."""
        return _SyncEmbeddedCtx(db_path, port)

    # -- lifecycle -----------------------------------------------------
    def _ensure_started(self) -> None:
        if self._url is None and self._embedded is None:
            self._embedded = _EmbeddedServer.start()
            self._url = self._embedded.url

    def _ensure_http(self) -> httpx.Client:
        self._ensure_started()
        assert self._http is None or True
        if self._http is None:
            headers: dict[str, str] = {}
            if self._key:
                token = self._key
                if not token.startswith("Bearer "):
                    token = f"Bearer {token}"
                headers["Authorization"] = token
            self._http = httpx.Client(
                base_url=self._url or "http://nyx.test",
                headers=headers,
                timeout=self._timeout,
                transport=self._transport,
            )
        return self._http

    def close(self) -> None:
        if self._http is not None:
            self._http.close()
            self._http = None
        if self._embedded is not None:
            self._embedded.stop()
            self._embedded = None
        if self._external_server is not None:
            self._external_server.stop()
            self._external_server = None

    def __enter__(self) -> "Nyx":
        self._ensure_started()
        return self

    def __exit__(self, *exc: Any) -> None:
        self.close()

    # -- transport -----------------------------------------------------
    def _backoff_sleep(self, attempt: int) -> None:
        base = min(self._retry_backoff_s * (2**attempt), 2.0)
        time.sleep(base + random.uniform(0, self._retry_backoff_s))

    def _request(
        self,
        method: str,
        path: str,
        *,
        json_body: Any = None,
        params: Mapping[str, Any] | None = None,
    ) -> httpx.Response:
        client = self._ensure_http()
        last_exc: Exception | None = None
        for attempt in range(self._max_retries + 1):
            try:
                resp = client.request(method, path, json=json_body, params=params)
            except httpx.TransportError as exc:
                last_exc = exc
                if attempt < self._max_retries:
                    self._backoff_sleep(attempt)
                    continue
                raise NyxApiError(
                    "transport_error", str(exc), status=None, retryable=True
                ) from exc
            if 200 <= resp.status_code < 300:
                return resp
            err = _api_error_from_response(resp)
            if attempt < self._max_retries and (
                err.retryable or resp.status_code in _RETRY_STATUSES
            ):
                self._backoff_sleep(attempt)
                continue
            raise err
        raise NyxApiError(  # pragma: no cover - loop always returns/raises
            "transport_error", str(last_exc), status=None, retryable=True
        )

    def _request_json(
        self,
        method: str,
        path: str,
        *,
        json_body: Any = None,
        params: Mapping[str, Any] | None = None,
    ) -> Any:
        resp = self._request(method, path, json_body=json_body, params=params)
        if resp.content.strip() == b"":
            return {}
        return resp.json()

    def _request_bytes(self, method: str, path: str) -> bytes:
        return self._request(method, path).content

    # -- core ops --------------------------------------------------------
    def health(self) -> bool:
        self._ensure_started()
        try:
            resp = httpx.get(f"{self._url}/healthz", timeout=5.0)
            return resp.status_code == 200
        except Exception:
            return False

    def scrape(self, url: str, **options: Any) -> ScrapeResult:
        """Scrape one URL; returns the generated `ScrapeResult` dataclass.

        Extra keyword options pass through to the wire body
        (`only_main_content`, `render`, `formats`, `extract`, ...).
        `formats` defaults server-side to `["markdown"]`.
        """
        body: dict[str, Any] = {"url": url}
        body.update(options)
        data = self._request_json("POST", "/v1/scrape", json_body=_drop_none(body))
        return _scrape_result(data)

    def map(
        self,
        url: str,
        *,
        include: list[str] | None = None,
        respect_robots: bool | None = None,
        **kw: Any,
    ) -> Any:
        body = _drop_none(
            {"url": url, "include": include, "respect_robots": respect_robots, **kw}
        )
        return self._request_json("POST", "/v1/map", json_body=body)

    def extract(
        self,
        url: str | None = None,
        *,
        schema: Any = None,
        strategy: str | None = None,
        html: str | None = None,
        **kw: Any,
    ) -> Any:
        body = _drop_none(
            {"url": url, "schema": schema, "strategy": strategy, "html": html, **kw}
        )
        return self._request_json("POST", "/v1/extract", json_body=body)

    @property
    def crawl(self) -> _CrawlNS:
        return _CrawlNS(self)

    def crawl_start(self, seeds: str | list[str], **spec: Any) -> JobHandle:
        return self.crawl.start(seeds, **spec)

    def scrape_many(
        self,
        urls: list[str],
        *,
        dataset: str | None = None,
        wait: bool = False,
        timeout: float = 120.0,
    ) -> JobHandle:
        body = _drop_none({"urls": list(urls), "dataset": dataset})
        data = self._request_json("POST", "/v1/scrape/batch", json_body=body)
        handle = _started_from_crawl_started(data, self, JobHandle)
        if wait:
            handle.wait(timeout=timeout)
        return handle

    def extract_many(
        self,
        urls: list[str],
        schema: Any,
        *,
        strategy: str | None = None,
        dataset: str | None = None,
        wait: bool = False,
        timeout: float = 120.0,
    ) -> JobHandle:
        body = _drop_none(
            {
                "urls": list(urls),
                "schema": schema,
                "strategy": strategy,
                "dataset": dataset,
            }
        )
        data = self._request_json("POST", "/v1/extract/batch", json_body=body)
        handle = _started_from_crawl_started(data, self, JobHandle)
        if wait:
            handle.wait(timeout=timeout)
        return handle

    def wait_for_job(
        self, job_id: str, timeout: float = 120.0, interval: float = 0.25
    ) -> dict[str, Any]:
        deadline = time.monotonic() + timeout
        while True:
            status = self.jobs.get(job_id)
            if str(status.get("state")) in _TERMINAL_STATES:
                return status
            if time.monotonic() >= deadline:
                raise TimeoutError(
                    f"job {job_id} did not reach a terminal state within {timeout}s"
                )
            time.sleep(interval)

    def job_events(self, job_id: str, after_seq: int = 0) -> Iterator[dict[str, Any]]:
        self._ensure_started()
        client = self._ensure_http()
        parser = _SseParser()
        with client.stream(
            "GET",
            f"/v1/jobs/{_q(job_id)}/events",
            params=_params({"after_seq": after_seq}),
        ) as resp:
            if resp.status_code >= 300:
                resp.read()
                raise _api_error_from_response(resp)
            for line in resp.iter_lines():
                ev = parser.feed(line)
                if ev is not None:
                    yield ev
        ev = parser.flush()
        if ev is not None:
            yield ev

    def recall(
        self, query: str, limit: int | None = None, cursor: str | None = None
    ) -> Any:
        return self._request_json(
            "GET",
            "/v1/recall",
            params=_params({"query": query, "limit": limit, "cursor": cursor}),
        )

    # -- namespaces ------------------------------------------------------
    @property
    def jobs(self) -> _JobsNS:
        return _JobsNS(self)

    @property
    def datasets(self) -> _DatasetsNS:
        return _DatasetsNS(self)

    def dataset(self, dataset_id: str) -> _DatasetHandle:
        return _DatasetHandle(self, dataset_id)

    @property
    def monitors(self) -> _MonitorsNS:
        return _MonitorsNS(self)

    @property
    def webhooks(self) -> _WebhooksNS:
        return _WebhooksNS(self)

    @property
    def schedules(self) -> _SchedulesNS:
        return _SchedulesNS(self)

    @property
    def principals(self) -> _PrincipalsNS:
        return _PrincipalsNS(self)


# ---------------------------------------------------------------------------
# Async mirror
# ---------------------------------------------------------------------------


class _AsyncCrawlNS:
    def __init__(self, client: "AsyncNyx") -> None:
        self._client = client

    async def start(self, seeds: str | list[str], **spec: Any) -> AsyncJobHandle:
        seed_list = [seeds] if isinstance(seeds, str) else list(seeds)
        schedule = spec.pop("schedule", None)
        body: dict[str, Any] = {"spec": _drop_none({"seeds": seed_list, **spec})}
        if schedule is not None:
            body["schedule"] = schedule
        data = await self._client._request_json("POST", "/v1/crawl", json_body=body)
        return _started_from_crawl_started(data, self._client, AsyncJobHandle)


class _AsyncJobsNS:
    def __init__(self, client: "AsyncNyx") -> None:
        self._client = client

    async def get(self, job_id: str) -> dict[str, Any]:
        return await self._client._request_json("GET", f"/v1/jobs/{_q(job_id)}")

    async def list(
        self,
        status: str | None = None,
        op: str | None = None,
        limit: int | None = None,
        cursor: str | None = None,
    ) -> Any:
        return await self._client._request_json(
            "GET",
            "/v1/jobs",
            params=_params(
                {"status": status, "op": op, "limit": limit, "cursor": cursor}
            ),
        )

    async def cancel(self, job_id: str) -> dict[str, Any]:
        return await self._client._request_json(
            "POST", f"/v1/jobs/{_q(job_id)}/cancel", json_body={}
        )

    async def events(
        self, job_id: str, after_seq: int = 0
    ) -> AsyncIterator[dict[str, Any]]:
        async for ev in self._client.job_events(job_id, after_seq=after_seq):
            yield ev

    async def wait(
        self, job_id: str, timeout: float = 120.0, interval: float = 0.25
    ) -> dict[str, Any]:
        return await self._client.wait_for_job(
            job_id, timeout=timeout, interval=interval
        )

    async def artifact(self, job_id: str) -> bytes:
        return await self._client._request_bytes(
            "GET", f"/v1/jobs/{_q(job_id)}/artifact"
        )


class _AsyncDatasetHandle:
    def __init__(self, client: "AsyncNyx", dataset_id: str) -> None:
        self._client = client
        self.id = dataset_id

    async def get(self) -> dict[str, Any]:
        return await self._client.datasets.get(self.id)

    async def items(
        self, limit: int | None = None, cursor: str | None = None
    ) -> dict[str, Any]:
        return await self._client.datasets.items(self.id, limit=limit, cursor=cursor)

    async def export(self, format: str = "jsonl") -> AsyncJobHandle:
        return await self._client.datasets.export(self.id, format=format)

    async def reprocess(self, **kw: Any) -> AsyncJobHandle:
        return await self._client.datasets.reprocess(self.id, **kw)


class _AsyncDatasetsNS:
    def __init__(self, client: "AsyncNyx") -> None:
        self._client = client

    async def list(self) -> Any:
        return await self._client._request_json("GET", "/v1/datasets")

    async def get(self, dataset_id: str) -> dict[str, Any]:
        return await self._client._request_json("GET", f"/v1/datasets/{_q(dataset_id)}")

    async def items(
        self, dataset_id: str, limit: int | None = None, cursor: str | None = None
    ) -> dict[str, Any]:
        resp = await self._client._request(
            "GET",
            f"/v1/datasets/{_q(dataset_id)}/items",
            params=_params({"limit": limit, "cursor": cursor}),
        )
        data = [json.loads(line) for line in resp.text.splitlines() if line.strip()]
        return {"data": data, "next_cursor": resp.headers.get("x-next-cursor")}

    async def export(self, dataset_id: str, format: str = "jsonl") -> AsyncJobHandle:
        data = await self._client._request_json(
            "POST",
            f"/v1/datasets/{_q(dataset_id)}/export",
            json_body={"format": format},
        )
        return _started_from_crawl_started(data, self._client, AsyncJobHandle)

    async def reprocess(self, dataset_id: str, **kw: Any) -> AsyncJobHandle:
        data = await self._client._request_json(
            "POST",
            f"/v1/datasets/{_q(dataset_id)}/reprocess",
            json_body=_drop_none(kw),
        )
        return _started_from_crawl_started(data, self._client, AsyncJobHandle)


class _AsyncMonitorsNS:
    def __init__(self, client: "AsyncNyx") -> None:
        self._client = client

    async def create(
        self,
        targets: list[str],
        threshold: int | None = None,
        webhook_id: str | None = None,
        **kw: Any,
    ) -> Any:
        body = _drop_none(
            {
                "targets": list(targets),
                "threshold": threshold,
                "webhook_id": webhook_id,
                **kw,
            }
        )
        return await self._client._request_json("POST", "/v1/monitors", json_body=body)

    async def list(self) -> Any:
        return await self._client._request_json("GET", "/v1/monitors")

    async def diffs(
        self, monitor_id: str, limit: int | None = None, cursor: str | None = None
    ) -> Any:
        return await self._client._request_json(
            "GET",
            f"/v1/monitors/{_q(monitor_id)}/diffs",
            params=_params({"limit": limit, "cursor": cursor}),
        )


class _AsyncWebhooksNS:
    def __init__(self, client: "AsyncNyx") -> None:
        self._client = client

    async def create(
        self, url: str, secret: str, events: list[str] | None = None
    ) -> Any:
        body = _drop_none({"url": url, "secret": secret, "events": events})
        return await self._client._request_json("POST", "/v1/webhooks", json_body=body)

    async def list(self) -> Any:
        return await self._client._request_json("GET", "/v1/webhooks")

    async def delete(self, webhook_id: str) -> Any:
        return await self._client._request_json(
            "DELETE", f"/v1/webhooks/{_q(webhook_id)}"
        )


class _AsyncSchedulesNS:
    def __init__(self, client: "AsyncNyx") -> None:
        self._client = client

    async def create(self, payload: Mapping[str, Any]) -> Any:
        return await self._client._request_json(
            "POST", "/v1/schedules", json_body=dict(payload)
        )

    async def list(self) -> Any:
        return await self._client._request_json("GET", "/v1/schedules")

    async def delete(self, schedule_id: str) -> Any:
        return await self._client._request_json(
            "DELETE", f"/v1/schedules/{_q(schedule_id)}"
        )


class _AsyncPrincipalsNS:
    def __init__(self, client: "AsyncNyx") -> None:
        self._client = client

    async def list(self) -> Any:
        return await self._client._request_json("GET", "/v1/principals")

    async def create(self, payload: Mapping[str, Any]) -> Any:
        return await self._client._request_json(
            "POST", "/v1/principals", json_body=dict(payload)
        )

    async def revoke(self, principal_id: str) -> Any:
        return await self._client._request_json(
            "DELETE", f"/v1/principals/{_q(principal_id)}"
        )


class _AsyncEmbeddedCtx:
    def __init__(self, db_path: str | Path | None, port: int) -> None:
        self._db_path = db_path
        self._port = port
        self._server: _EmbeddedServer | None = None
        self._client: AsyncNyx | None = None

    async def __aenter__(self) -> "AsyncNyx":
        self._server = await asyncio.to_thread(
            _EmbeddedServer.start, self._db_path, self._port
        )
        self._client = AsyncNyx(url=self._server.url)
        self._client._external_server = self._server
        return self._client

    async def __aexit__(self, *exc: Any) -> None:
        if self._client is not None:
            await self._client.aclose()
        if self._server is not None:
            await asyncio.to_thread(self._server.stop)


class AsyncNyx:
    """Asynchronous REST client (mirror of `Nyx`)."""

    def __init__(
        self,
        url: str | None = None,
        key: str | None = None,
        *,
        timeout: float = 30.0,
        max_retries: int = 3,
        retry_backoff_s: float = 0.1,
        transport: httpx.BaseTransport | None = None,
    ) -> None:
        self._url = url.rstrip("/") if url else None
        self._key = key
        self._timeout = timeout
        self._max_retries = max_retries
        self._retry_backoff_s = retry_backoff_s
        self._transport = transport
        self._http: httpx.AsyncClient | None = None
        self._embedded: _EmbeddedServer | None = None
        self._external_server: _EmbeddedServer | None = None

    @property
    def binary(self) -> str | None:
        return find_binary()

    @property
    def url(self) -> str | None:
        return self._url

    @classmethod
    def embedded(
        cls, db_path: str | Path | None = None, port: int = 0
    ) -> _AsyncEmbeddedCtx:
        """Async context manager spawning an embedded `nyx serve`."""
        return _AsyncEmbeddedCtx(db_path, port)

    async def _aensure_started(self) -> None:
        if self._url is None and self._embedded is None:
            self._embedded = await asyncio.to_thread(_EmbeddedServer.start)
            self._url = self._embedded.url

    async def _aensure_http(self) -> httpx.AsyncClient:
        await self._aensure_started()
        if self._http is None:
            headers: dict[str, str] = {}
            if self._key:
                token = self._key
                if not token.startswith("Bearer "):
                    token = f"Bearer {token}"
                headers["Authorization"] = token
            self._http = httpx.AsyncClient(
                base_url=self._url or "http://nyx.test",
                headers=headers,
                timeout=self._timeout,
                transport=self._transport,
            )
        return self._http

    async def aclose(self) -> None:
        if self._http is not None:
            await self._http.aclose()
            self._http = None
        if self._embedded is not None:
            await asyncio.to_thread(self._embedded.stop)
            self._embedded = None
        if self._external_server is not None:
            await asyncio.to_thread(self._external_server.stop)
            self._external_server = None

    async def __aenter__(self) -> "AsyncNyx":
        await self._aensure_started()
        return self

    async def __aexit__(self, *exc: Any) -> None:
        await self.aclose()

    async def _asleep_backoff(self, attempt: int) -> None:
        base = min(self._retry_backoff_s * (2**attempt), 2.0)
        await asyncio.sleep(base + random.uniform(0, self._retry_backoff_s))

    async def _request(
        self,
        method: str,
        path: str,
        *,
        json_body: Any = None,
        params: Mapping[str, Any] | None = None,
    ) -> httpx.Response:
        client = await self._aensure_http()
        last_exc: Exception | None = None
        for attempt in range(self._max_retries + 1):
            try:
                resp = await client.request(method, path, json=json_body, params=params)
            except httpx.TransportError as exc:
                last_exc = exc
                if attempt < self._max_retries:
                    await self._asleep_backoff(attempt)
                    continue
                raise NyxApiError(
                    "transport_error", str(exc), status=None, retryable=True
                ) from exc
            if 200 <= resp.status_code < 300:
                return resp
            err = _api_error_from_response(resp)
            if attempt < self._max_retries and (
                err.retryable or resp.status_code in _RETRY_STATUSES
            ):
                await self._asleep_backoff(attempt)
                continue
            raise err
        raise NyxApiError(  # pragma: no cover - loop always returns/raises
            "transport_error", str(last_exc), status=None, retryable=True
        )

    async def _request_json(
        self,
        method: str,
        path: str,
        *,
        json_body: Any = None,
        params: Mapping[str, Any] | None = None,
    ) -> Any:
        resp = await self._request(method, path, json_body=json_body, params=params)
        if resp.content.strip() == b"":
            return {}
        return resp.json()

    async def _request_bytes(self, method: str, path: str) -> bytes:
        return (await self._request(method, path)).content

    async def health(self) -> bool:
        await self._aensure_started()
        try:
            resp = await httpx.AsyncClient(timeout=5.0).get(f"{self._url}/healthz")
            return resp.status_code == 200
        except Exception:
            return False

    async def scrape(self, url: str, **options: Any) -> ScrapeResult:
        body: dict[str, Any] = {"url": url}
        body.update(options)
        data = await self._request_json(
            "POST", "/v1/scrape", json_body=_drop_none(body)
        )
        return _scrape_result(data)

    async def map(
        self,
        url: str,
        *,
        include: list[str] | None = None,
        respect_robots: bool | None = None,
        **kw: Any,
    ) -> Any:
        body = _drop_none(
            {"url": url, "include": include, "respect_robots": respect_robots, **kw}
        )
        return await self._request_json("POST", "/v1/map", json_body=body)

    async def extract(
        self,
        url: str | None = None,
        *,
        schema: Any = None,
        strategy: str | None = None,
        html: str | None = None,
        **kw: Any,
    ) -> Any:
        body = _drop_none(
            {"url": url, "schema": schema, "strategy": strategy, "html": html, **kw}
        )
        return await self._request_json("POST", "/v1/extract", json_body=body)

    async def extract_many(
        self,
        urls: list[str],
        schema: Any,
        *,
        strategy: str | None = None,
        dataset: str | None = None,
        wait: bool = False,
        timeout: float = 120.0,
    ) -> AsyncJobHandle:
        body = _drop_none(
            {
                "urls": list(urls),
                "schema": schema,
                "strategy": strategy,
                "dataset": dataset,
            }
        )
        data = await self._request_json("POST", "/v1/extract/batch", json_body=body)
        handle = _started_from_crawl_started(data, self, AsyncJobHandle)
        if wait:
            await handle.wait(timeout=timeout)
        return handle

    async def wait_for_job(
        self, job_id: str, timeout: float = 120.0, interval: float = 0.25
    ) -> dict[str, Any]:
        deadline = time.monotonic() + timeout
        while True:
            status = await self.jobs.get(job_id)
            if str(status.get("state")) in _TERMINAL_STATES:
                return status
            if time.monotonic() >= deadline:
                raise TimeoutError(
                    f"job {job_id} did not reach a terminal state within {timeout}s"
                )
            await asyncio.sleep(interval)

    async def job_events(
        self, job_id: str, after_seq: int = 0
    ) -> AsyncIterator[dict[str, Any]]:
        await self._aensure_started()
        client = await self._aensure_http()
        parser = _SseParser()
        async with client.stream(
            "GET",
            f"/v1/jobs/{_q(job_id)}/events",
            params=_params({"after_seq": after_seq}),
        ) as resp:
            if resp.status_code >= 300:
                await resp.aread()
                raise _api_error_from_response(resp)
            async for line in resp.aiter_lines():
                ev = parser.feed(line)
                if ev is not None:
                    yield ev
        ev = parser.flush()
        if ev is not None:
            yield ev

    async def recall(
        self, query: str, limit: int | None = None, cursor: str | None = None
    ) -> Any:
        return await self._request_json(
            "GET",
            "/v1/recall",
            params=_params({"query": query, "limit": limit, "cursor": cursor}),
        )

    @property
    def jobs(self) -> _AsyncJobsNS:
        return _AsyncJobsNS(self)

    @property
    def datasets(self) -> _AsyncDatasetsNS:
        return _AsyncDatasetsNS(self)

    def dataset(self, dataset_id: str) -> _AsyncDatasetHandle:
        return _AsyncDatasetHandle(self, dataset_id)

    @property
    def monitors(self) -> _AsyncMonitorsNS:
        return _AsyncMonitorsNS(self)

    @property
    def webhooks(self) -> _AsyncWebhooksNS:
        return _AsyncWebhooksNS(self)

    @property
    def schedules(self) -> _AsyncSchedulesNS:
        return _AsyncSchedulesNS(self)

    @property
    def principals(self) -> _AsyncPrincipalsNS:
        return _AsyncPrincipalsNS(self)
