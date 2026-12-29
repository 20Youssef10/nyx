#!/usr/bin/env python3
"""Dependency-direction gate (architecture §2, repo-structure boundary rules).

Asserts that internal crate dependencies flow only along allowed edges:

    surfaces -> nyx-iface -> platform -> engine -> store

with the two documented exceptions (nyx-crawl -> fetch/render;
nyx-monitors -> nyx-jobs for webhook dispatch). Also asserts the
`nyx-iface` hygiene rule: by default it may depend only on
serde/serde_json/schemars (utoipa opt-in only) — never tokio & friends.

Exits 1 with a per-edge report on violation; prints a summary on success.
Run via `just check-deps` or directly: python3 scripts/check-deps.py
"""

from __future__ import annotations

import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

# Permitted internal edges (dependency -> allowed dependencies).
# Phase 0 stubs use a subset; the map is the architecture §2 target state.
ALLOWED: dict[str, set[str]] = {
    "nyx-iface": set(),
    "nyx-store": set(),
    "nyx-fetch": set(),
    # nyx-render -> nyx-fetch: render-path requests are classified by the
    # fetch SSRF classifier (security M1; engine -> engine downward).
    # nyx-render -> nyx-iface (Phase 3 Batch 1, architecture §8.1):
    # the Chromium adapter consumes the shared typed action/target/dump
    # schemas; no tokio/engine types enter nyx-iface (hygiene enforced).
    "nyx-render": {"nyx-fetch", "nyx-iface"},
    # Batch 4: nyx-extract -> nyx-llm is the injected trait object
    # only (architecture §5.1: the llm: rung depends on the trait,
    # never on HTTP/config inside nyx-extract).
    "nyx-extract": {"nyx-plugin-api", "nyx-llm"},
    # Batch 4: provider abstraction only; HTTP (workspace reqwest,
    # rustls) lives here, budgets/audit are composed by callers.
    "nyx-llm": {"nyx-iface"},
    "nyx-plugin-api": {"nyx-iface"},
    "nyx-crawl": {"nyx-fetch", "nyx-render", "nyx-extract", "nyx-store"},
    # Batch 1: nyx-jobs is a platform service cooperating with nyx-auth
    # (budget/audit at submit) and nyx-crawl (execution) + nyx-fetch
    # (worker fetch options) — same-layer platform edges, documented in
    # PHASE2 WS1/WS2 (jobs <-> auth composition owned by JobService).
    "nyx-jobs": {
        "nyx-store",
        "nyx-iface",
        "nyx-auth",
        "nyx-crawl",
        "nyx-fetch",
        "nyx-extract",
        # Batch 4: answer service + llm: rung compose the provider
        # trait (budgets/audit stay in jobs/auth).
        "nyx-llm",
    },
    "nyx-auth": {"nyx-store", "nyx-iface"},
    # Phase 3 Batch 1: nyx-session is the platform session service
    # composing store+auth+render+extract (the nyx-jobs pattern);
    # surfaces depend on it, never the reverse (architecture §8.1).
    "nyx-session": {
        "nyx-iface",
        "nyx-store",
        "nyx-auth",
        "nyx-render",
        "nyx-extract",
        "nyx-fetch",
        # Batch 2: narrow lease/profile surface only (no KDF/passphrase
        # types cross this edge — architecture §3).
        "nyx-vault",
    },
    # Phase 3 Batch 2: vault isolates the new crypto deps + unlock
    # lifecycle; persistence via the store trait only.
    "nyx-vault": {"nyx-store", "nyx-iface"},
    "nyx-monitors": {
        "nyx-store",
        "nyx-extract",
        "nyx-jobs",
        "nyx-iface",
        "nyx-crawl",
        "nyx-fetch",
    },
    # Batch 2: the REST surface hosts platform services (jobs/auth/store)
    # in-process; edges point surface -> platform only.
    "nyx-server": {
        "nyx-iface",
        "nyx-store",
        "nyx-jobs",
        "nyx-auth",
        "nyx-fetch",
        "nyx-extract",
        "nyx-monitors",
        "nyx-mcp",
        "nyx-session",
        # Batch 2: vault lifecycle routes (owner-only; secrets never
        # traverse MCP — REST/CLI only).
        "nyx-vault",
    },
    # Batch 4: MCP is a surface over the same platform services as REST.
    "nyx-mcp": {
        "nyx-iface",
        "nyx-store",
        "nyx-jobs",
        "nyx-auth",
        "nyx-monitors",
        "nyx-fetch",
        "nyx-extract",
        "nyx-session",
    },
    # nyx-cli is the binary shell: direct personalities (embedded engine,
    # architecture §4.1) may call engine crates; serve/mcp personalities
    # go through their own surface crates.
    "nyx-cli": {
        # Batch 2: embedded CLI delegates shared scrape/map execution
        # (and its §8 error table) to the nyx-jobs platform service.
        "nyx-jobs",
        "nyx-auth",
        "nyx-iface",
        "nyx-server",
        "nyx-mcp",
        "nyx-fetch",
        "nyx-extract",
        "nyx-crawl",
        "nyx-store",
        "nyx-render",
        "nyx-session",
        # Batch 2: `nyx vault …` lifecycle commands + session hosts
        # attach the vault lease surface.
        "nyx-vault",
        # Batch 4: doctor LLM line + `nyx answer` config resolution.
        "nyx-llm",
    },
    # nyx-bench is a top-of-tree test surface (bench-v0-plan §1.1): it may
    # link engine crates directly for embedded replay measurement.
    # Batch 9 agent-experiment additionally links nyx-mcp/nyx-auth for
    # the in-process MCP surface (measurement only, bench-v0 §1.1).
    "nyx-bench": {
        "nyx-iface",
        "nyx-extract",
        "nyx-fetch",
        "nyx-crawl",
        "nyx-store",
        "nyx-mcp",
        "nyx-auth",
        "nyx-jobs",
        # Batch 6: session soak (real SessionService + Chromium
        # factory in-process) and golden replay (production
        # ChromiumCdpRuntime launch path) — top-of-tree test
        # surface only, same justification as the edges above.
        "nyx-session",
        "nyx-render",
    },
}

IFACE_DEFAULT_ALLOWED_EXTERNAL = {"serde", "serde_json", "schemars"}


def load_toml(path: Path) -> dict:
    with path.open("rb") as fh:
        return tomllib.load(fh)


def internal_deps(manifest: dict, member_names: set[str]) -> set[str]:
    deps = manifest.get("dependencies", {})
    result = set()
    for name, value in deps.items():
        if name in member_names:
            result.add(name)
        elif isinstance(value, dict) and "path" in value:
            # Path dep to a non-member (e.g. excluded crate): report too.
            result.add(name)
    return result


def main() -> int:
    workspace = load_toml(ROOT / "Cargo.toml")
    members: list[str] = workspace["workspace"]["members"]

    manifests: dict[str, dict] = {}
    names: set[str] = set()
    for member in members:
        manifest = load_toml(ROOT / member / "Cargo.toml")
        name = manifest["package"]["name"]
        manifests[name] = manifest
        names.add(name)

    violations: list[str] = []
    edges = 0
    for name, manifest in sorted(manifests.items()):
        allowed = ALLOWED.get(name)
        if allowed is None:
            violations.append(
                f"{name}: no ALLOWED entry (update scripts/check-deps.py)"
            )
            continue
        for dep in sorted(internal_deps(manifest, names)):
            edges += 1
            if dep not in allowed:
                violations.append(
                    f"{name} -> {dep}: edge not allowed by architecture §2"
                )

    iface = manifests.get("nyx-iface", {})
    iface_deps = set(iface.get("dependencies", {}).keys())
    forbidden = iface_deps - IFACE_DEFAULT_ALLOWED_EXTERNAL - {"utoipa"}
    if forbidden:
        violations.append(
            "nyx-iface: default dependencies must be serde/serde_json/schemars "
            f"only (utoipa opt-in); found extras: {sorted(forbidden)}"
        )

    if violations:
        print("dependency-direction violations:")
        for violation in violations:
            print(f"  - {violation}")
        return 1
    print(f"check-deps OK: {len(manifests)} workspace crates, {edges} internal edges")
    return 0


if __name__ == "__main__":
    sys.exit(main())
