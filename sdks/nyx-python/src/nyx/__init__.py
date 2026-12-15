"""Nyx Python SDK (Phase 2 Batch 6, api-spec §6).

Sync `Nyx` + async `AsyncNyx` REST clients, embedded `nyx serve`
launcher, SSE job-event streaming, and webhook signature helpers.
Binary discovery is locked: `$NYX_BINARY`, else `nyx` on PATH, else
remote-only against `nyx serve`. No binary is bundled into this
package in v1, and the SDK never touches the database directly.
See `_client.py` module docs for return-shape decisions.
"""

from __future__ import annotations

from ._client import (
    AsyncJobHandle,
    AsyncNyx,
    JobHandle,
    Nyx,
    NyxApiError,
    NyxConfigurationRequiredError,
    NyxNotConfiguredError,
    find_binary,
    verify_webhook_signature,
    webhook_signature_header,
)
from .models import (
    CrawlSpec,
    ExtractResult,
    JobStatus,
    MapResult,
    ScrapeRequest,
    ScrapeResult,
)

__all__ = [
    "AsyncJobHandle",
    "AsyncNyx",
    "CrawlSpec",
    "ExtractResult",
    "JobHandle",
    "JobStatus",
    "MapResult",
    "Nyx",
    "NyxApiError",
    "NyxConfigurationRequiredError",
    "NyxNotConfiguredError",
    "ScrapeRequest",
    "ScrapeResult",
    "find_binary",
    "verify_webhook_signature",
    "webhook_signature_header",
]
__version__ = "0.1.0"
