# NyxBench (bench/)

Public benchmark corpora and harness (testing-and-benchmarks.md). Phase 0
ships only the foundations: the fixture site (`corpora/fixture-site/`, a
static page plus two JS apps and a permissive robots.txt), the stdlib
fixture server (`fixture-server/server.py`), and the first golden pair
(`corpora/golden/toy_title.golden.txt`, exercised by
`crates/nyx-extract/tests/golden_toy.rs`).

Every corpus page must carry a rights-ledger entry (source permission,
redistribution licence, capture date, robots status) before it lands —
robots-friendly is not a redistribution licence. Phase 1 grows this into
the nightly NyxBench gates (markdown fidelity, throughput floors).
