"""Shared deterministic fixture-page model (bench-v0-plan §2.3).

ONE implementation used by both the fixture server's /gen/<host>/<n>
routes and bench/fixture-server/generate_fixture.py, so served bytes
and generator hashes can never drift apart.

Graph (reachability argument): seeds are {(h, 0) for h in 0..H}. Every
page (h, i) links to (h, i+1) — the per-host chain — so by induction
on i every page is reachable from its host seed (h, 0) regardless of
the cross-host jumps. Cross-host successors ((h*31 + i*7 + 11) % H,
(i*37 + 13) % len(target host)) add shortcuts only; they never affect
reachability. Backlink (h, i-1) is included for realism.

Seeds: SplitMix64 stream seeded from (SEED, host_index, page_index) —
integer-only arithmetic, no `random`, no `hash()` — byte-identical
across Python versions and processes.
"""

from __future__ import annotations

MASK64 = (1 << 64) - 1
SEED = 20261214
DEFAULT_HOSTS = 20
DEFAULT_PAGES = 100000

WORDS = (
    "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu "
    "nu xi omicron pi rho sigma tau upsilon phi chi psi omega river meadow "
    "harbor lantern compass velvet"
).split()


def splitmix64_stream(seed: int):
    state = seed & MASK64
    while True:
        state = (state + 0x9E3779B97F4A7C15) & MASK64
        z = state
        z = ((z ^ (z >> 30)) * 0xBF58476D1CE4E5B9) & MASK64
        z = ((z ^ (z >> 27)) * 0x94D049BB133111EB) & MASK64
        yield (z ^ (z >> 31)) & MASK64


def fnv1a64(data: bytes) -> int:
    h = 0xCBF29CE484222325
    for b in data:
        h = ((h ^ b) * 0x100000001B3) & MASK64
    return h


def host_label(host_index: int) -> str:
    return f"h{host_index}"


def host_index_from_label(label: str) -> int:
    """Map a /gen/<label>/<n> host label to its model host index.

    Canonical labels are `h<index>` (what the generator/suites emit);
    any other label hashes deterministically into the index space so
    serving stays byte-stable for arbitrary labels too.
    """
    if label.startswith("h") and label[1:].isdigit():
        return int(label[1:])
    return fnv1a64(label.encode()) % 100000


def per_host_len(host_index: int, total_pages: int, host_count: int) -> int:
    base, rem = divmod(total_pages, host_count)
    return base + (1 if host_index < rem else 0)


def successors(
    host_index: int, page_index: int, total_pages: int, host_count: int
) -> list[tuple[int, int]]:
    """Deterministic link targets (host_index, page_index)."""
    length = per_host_len(host_index, total_pages, host_count)
    out: list[tuple[int, int]] = []
    if page_index + 1 < length:
        out.append((host_index, page_index + 1))
    if page_index > 0:
        out.append((host_index, page_index - 1))
    # Cross-host jump (deterministic pseudo-random target).
    th = (host_index * 31 + page_index * 7 + 11) % host_count
    tlen = per_host_len(th, total_pages, host_count)
    if tlen > 0:
        ti = (page_index * 37 + 13) % tlen
        if (th, ti) != (host_index, page_index):
            out.append((th, ti))
    # Deduplicate preserving order.
    seen: set[tuple[int, int]] = set()
    uniq: list[tuple[int, int]] = []
    for item in out:
        if item not in seen:
            seen.add(item)
            uniq.append(item)
    return uniq


def page_html(
    host_index: int,
    page_index: int,
    total_pages: int = DEFAULT_PAGES,
    host_count: int = DEFAULT_HOSTS,
) -> bytes:
    seed = (
        SEED
        ^ ((host_index + 1) * 0x9E3779B97F4A7C15 & MASK64)
        ^ ((page_index + 1) * 0xBF58476D1CE4E5B9 & MASK64)
    )
    rng = splitmix64_stream(seed)

    def pick() -> str:
        return WORDS[next(rng) % len(WORDS)]

    def sentence() -> str:
        return " ".join(pick() for _ in range(5 + next(rng) % 8)).capitalize() + "."

    label = host_label(host_index)
    title = f"Generated {label} page {page_index}"
    paras = "\n".join(f"<p>{sentence()} {sentence()}</p>" for _ in range(3))
    links = " ".join(
        f'<a href="/gen/{host_label(th)}/{ti}">link {i + 1}</a>'
        for i, (th, ti) in enumerate(
            successors(host_index, page_index, total_pages, host_count)
        )
    )
    body = (
        '<!DOCTYPE html>\n<html lang="en"><head><meta charset="utf-8">'
        f"<title>{title}</title></head><body><main>"
        f"<h1>{title}</h1>\n{paras}\n"
        f"<p>{links}</p>"
        "</main></body></html>\n"
    )
    return body.encode()


def canonical_url(host_index: int, page_index: int) -> str:
    return f"https://fixture.nyx.test/gen/{host_label(host_index)}/{page_index}"
