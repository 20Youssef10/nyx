"""Batch 6 Python SDK unit tests (httpx MockTransport; no network).

Run: PYTHONPATH=sdks/nyx-python/src python3 -m unittest discover -s sdks/nyx-python/tests
"""

from __future__ import annotations

import hashlib
import hmac
import unittest
from typing import Any
from unittest import mock

import httpx

from nyx import (
    AsyncNyx,
    Nyx,
    NyxApiError,
    NyxConfigurationRequiredError,
    NyxNotConfiguredError,
    verify_webhook_signature,
    webhook_signature_header,
)
from nyx._client import _SseParser, _free_loopback_port

SCRAPE_JSON = {
    "url": "https://example.com/",
    "final_url": "https://example.com/",
    "snapshot_id": "sha256:abc",
    "status": 200,
    "markdown": "# Example\n",
    "links": {
        "count": 1,
        "internal": 1,
        "external": 0,
        "items": ["https://example.com/a"],
    },
    "metadata": {"title": "Example", "content_type": "text/html"},
    "usage": {
        "requests": 1,
        "retries": 0,
        "bytes_in": 10,
        "duration_ms": 5,
        "markdown_chars": 10,
        "token_estimate": 3,
        "render": False,
    },
    "source_trust": "untrusted_web_content",
}


def error_body(code="not_found", message="thing not found", status=404, **kw):
    err = {"code": code, "message": message, "status": status, "retryable": False}
    err.update(kw)
    return {"error": err}


class ScrapeTests(unittest.TestCase):
    def test_scrape_returns_dataclass_and_sends_auth(self) -> None:
        seen: dict[str, Any] = {}

        def handler(request: httpx.Request) -> httpx.Response:
            seen["auth"] = request.headers.get("authorization")
            seen["body"] = __import__("json").loads(request.content)
            return httpx.Response(200, json=SCRAPE_JSON)

        client = Nyx(
            url="http://nyx.test",
            key="nyx_deadbeef",
            transport=httpx.MockTransport(handler),
        )
        result = client.scrape("https://example.com/", only_main_content=True)
        self.assertEqual(result.markdown, "# Example\n")
        self.assertEqual(result.snapshot_id, "sha256:abc")
        self.assertEqual(result.metadata.title, "Example")
        self.assertEqual(result.links.items, ["https://example.com/a"])
        self.assertEqual(result.usage.token_estimate, 3)
        self.assertEqual(seen["auth"], "Bearer nyx_deadbeef")
        self.assertEqual(seen["body"]["url"], "https://example.com/")
        self.assertTrue(seen["body"]["only_main_content"])
        client.close()

    def test_error_mapping(self) -> None:
        def handler(request: httpx.Request) -> httpx.Response:
            return httpx.Response(
                404,
                json=error_body(hint="check the id", op="job.get", request_id="req_1"),
            )

        client = Nyx(url="http://nyx.test", transport=httpx.MockTransport(handler))
        with self.assertRaises(NyxApiError) as ctx:
            client.jobs.get("job_missing")
        err = ctx.exception
        self.assertEqual(err.code, "not_found")
        self.assertEqual(err.status, 404)
        self.assertEqual(err.hint, "check the id")
        self.assertEqual(err.op, "job.get")
        self.assertEqual(err.request_id, "req_1")
        self.assertFalse(err.is_configuration_required)
        client.close()

    def test_configuration_required_is_distinct(self) -> None:
        def handler(request: httpx.Request) -> httpx.Response:
            return httpx.Response(
                503,
                json=error_body(
                    code="configuration_required",
                    message="answer is not configured",
                    status=503,
                    retryable=False,
                ),
            )

        client = Nyx(url="http://nyx.test", transport=httpx.MockTransport(handler))
        with self.assertRaises(NyxConfigurationRequiredError) as ctx:
            client.recall("anything")
        self.assertTrue(ctx.exception.is_configuration_required)
        client.close()

    def test_retry_then_success(self) -> None:
        calls = {"n": 0}

        def handler(request: httpx.Request) -> httpx.Response:
            calls["n"] += 1
            if calls["n"] < 3:
                return httpx.Response(
                    503,
                    json=error_body(
                        code="storage_busy", message="busy", status=503, retryable=True
                    ),
                )
            return httpx.Response(200, json=SCRAPE_JSON)

        client = Nyx(
            url="http://nyx.test",
            transport=httpx.MockTransport(handler),
            retry_backoff_s=0.0,
        )
        result = client.scrape("https://example.com/")
        self.assertEqual(result.status, 200)
        self.assertEqual(calls["n"], 3)
        client.close()


class SseParserTests(unittest.TestCase):
    def test_frames_comments_and_multiline_data(self) -> None:
        parser = _SseParser()
        events = []
        for line in [
            ": heartbeat",
            "event: page",
            'data: {"url":"https://example.com/a","status":200}',
            "",
            "event: job.progress",
            'data: {"pages": 1,',
            'data: "queued": 2}',
            "",
        ]:
            ev = parser.feed(line)
            if ev is not None:
                events.append(ev)
        tail = parser.flush()
        if tail is not None:
            events.append(tail)
        self.assertEqual(len(events), 2)
        self.assertEqual(events[0]["event"], "page")
        self.assertEqual(events[0]["data"]["status"], 200)
        self.assertEqual(events[1]["event"], "job.progress")
        self.assertEqual(events[1]["data"], {"pages": 1, "queued": 2})


class WebhookTests(unittest.TestCase):
    def test_known_vector(self) -> None:
        payload = b'{"event":"job.completed"}'
        secret = "s3cret-key-for-tests"
        expected = hmac.new(secret.encode(), payload, hashlib.sha256).hexdigest()
        self.assertEqual(
            webhook_signature_header(payload, secret), f"sha256={expected}"
        )
        self.assertTrue(verify_webhook_signature(payload, secret, f"sha256={expected}"))
        self.assertTrue(verify_webhook_signature(payload, secret, expected))
        self.assertFalse(
            verify_webhook_signature(payload, secret, "sha256=" + "0" * 64)
        )
        self.assertFalse(
            verify_webhook_signature(b"tampered", secret, f"sha256={expected}")
        )


class EmbeddedLauncherTests(unittest.TestCase):
    def test_free_port_is_sane(self) -> None:
        self.assertGreater(_free_loopback_port(), 0)

    def test_missing_binary_fails_loudly(self) -> None:
        with mock.patch("shutil.which", return_value=None):
            with self.assertRaises(NyxNotConfiguredError) as ctx:
                with Nyx.embedded():
                    pass
        self.assertIn("NYX_BINARY", str(ctx.exception))


class AsyncClientTests(unittest.IsolatedAsyncioTestCase):
    async def test_async_scrape_and_events(self) -> None:
        sse_body = (
            "event: page\n"
            'data: {"url":"https://example.com/","status":200}\n'
            "\n"
            "event: job.completed\n"
            'data: {"job_id":"job_1","state":"completed","pages":1}\n'
            "\n"
        )

        def handler(request: httpx.Request) -> httpx.Response:
            if request.url.path == "/v1/scrape":
                return httpx.Response(200, json=SCRAPE_JSON)
            if request.url.path == "/v1/jobs/job_1/events":
                return httpx.Response(
                    200,
                    content=sse_body,
                    headers={"content-type": "text/event-stream"},
                )
            return httpx.Response(404, json=error_body())

        client = AsyncNyx(url="http://nyx.test", transport=httpx.MockTransport(handler))
        result = await client.scrape("https://example.com/")
        self.assertEqual(result.metadata.title, "Example")
        events = [ev async for ev in client.job_events("job_1")]
        self.assertEqual([e["event"] for e in events], ["page", "job.completed"])
        await client.aclose()


if __name__ == "__main__":
    unittest.main()
