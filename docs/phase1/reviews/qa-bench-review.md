# QA review — NyxBench v0 first slice (bench harness, corpus, fixture server, nightly)

> Scope: HEAD `a75ecca` (commits `e6f8c71` harness crate, `aee5a24`
> fixture server v1 + corpus, `a75ecca` bench.yml) against
> `docs/phase1/bench-v0-plan.md`. Read-only verification, 14 Dec 2026:
> fixture server run locally and probed (Python `http.client` +
> `curl`), corpus hashes recomputed with Python, scorer logic ported
> line-for-line to Python to execute its claimed values (no cargo, per
> repo rule — CI is quota-blocked, so the harness is reviewed **as
> written**, never compiled). Backend claims checked: 16 manifest
> pages / 14 scored / 3 held-out / 2 render-required, 30-entry ledger,
> scorer v1 with unit vectors, null report-only baselines, nightly =
> fidelity-replay + scrape-smoke.

## Verdict summary

The slice is **honestly scoped and mostly delivered**, with no
fabricated numbers found: every backend claim reproduces exactly.
But it is **not yet CI-proven**, and two plan items (server-ceiling
suite, 100k generator script) are missing without being declared
missing. One likely first-CI lint failure (unused import under
`clippy -D warnings`) and two scorer defects (leakage metric,
both-empty F1 inflation) should be fixed before the first baseline
is committed, because baseline numbers will otherwise bake in the
defects.

| Plan item | Verdict | Evidence (§ below) |
|---|---|---|
| §1.1 Runner crate `bench/harness`, workspace member, check-deps edge | **Delivered** | Root `members` + ALLOWED entry present; `python3 scripts/check-deps.py` → OK, 14 crates (§4). |
| §1.3 Embedded-primary driving; CLI smoke; no `serve` HTTP | **Delivered** | `suites.rs` replay calls `nyx_extract::extract` in-process; smoke spawns `nyx scrape` (§4). |
| §1.2/§1.5 Results artefacts (results.json/methodology/per-page) | **Partial** | Writers exist and are honest, but schema is stripped: no engine/pipeline/host/competitor/measurement fields, no exact command lines in methodology, no failure `artefacts/` (§4). |
| §3.2 Scorer v1 formula + renormalisation | **Delivered** (formula) with defects | Weights/renormalisation exactly as planned; leakage + both-empty defects §1. |
| §3.2 Scorer unit vectors pin claimed values | **Mostly delivered** | 5 of 7 vectors assert exact values and port-reproduce; boilerplate vector is inequality-only §1. |
| §2.2 Corpus classes/counts (plan v0.0 ≈47/32) | **Partial** | 16/14 delivered and accurately reported; 5 classes absent from manifest, pagination 1 chain not 4 §2. |
| §2.2 Intent-authored goldens, held-out split | **Delivered with caveat** | Pairs are intent-consistent; held-out accounting real but skeleton-identical pages §2. |
| §2.4 Rights ledger completeness (JSON) | **Delivered** | 30/30 entries carry all 11 fields; hashes recompute clean §2. |
| §2.4 Ledger validation (executable) | **Partial** | Rust struct drops 6 fields — origin/licence/permission/date/robots/takedown are never validated §2. |
| §2.5 Fixture server v1 | **Delivered** | Live-probed: ephemeral port line, keep-alive, `/gen` determinism across restarts, all dynamic routes, robots modes §3. Minor: POST/HEAD 501 exception. |
| §2.3 /gen determinism | **Delivered** (route) | Same bytes across restarts (sha `0c706acf…` reproduced), host/n sensitivity §3. |
| §2.3 Generator script + `fixture100k.expected.json` | **Missing (undeclared)** | Neither file exists; no expected-hash validation anywhere §5. |
| §4.1.5 Server-ceiling suite | **Missing (undeclared)** | No subcommand in `main.rs`; not listed in README's "absent on purpose" list §5. |
| §3.1 Fidelity regression gate | **Partial** | Null-baseline report-only is honest (warn tier, exit 0); once baselined it blocks on *any* drop (plan: >0.02 warn / >0.05 block) and ignores per-class/held-out baseline fields §4. |
| §3.3/§3.4/§3.5 Throughput, 100k, soak, competitor | **Missing (declared)** | Absent on purpose per plan §4.4, stated in `lib.rs`, README, bench.yml header. Honest partial nightly. |
| §3.6 Nightly wiring (cron/permissions/timeouts/artefacts) | **Delivered with deviations** | Cron `17 3 * * *`, `contents: read`, no-cancel, 30 d retention, summary publishing all correct; two 30-min jobs vs planned profile job, no `NYX_GIT_SHA`, health-wait not fail-fast §4. |
| §5 Flake controls (disk-byte replay, sha asserts, ephemeral ports) | **Delivered** | Replay reads disk; validator sha-checks pages+ledger before scoring; OS-assigned ports probed live §2–§4. |

Backend claim audit: **16 pages / 14 scored / 3 held-out / 2
render-required — confirmed exactly. 30-entry ledger — confirmed.
Scorer formula — confirmed. Null baselines — confirmed. Nightly =
fidelity + smoke — confirmed.** The shortfalls are against the
*plan's* v0.0 targets, and the corpus shortfall (14 vs 32 scored) is
accurately reported in `bench/README.md`; the ceiling/generator
shortfalls are not reported anywhere.

---

## 1. Scorer (`bench/harness/src/score.rs`)

**Formula: correct.** `0.50·token_edit + 0.20·heading_f1 +
0.20·link_f1 + 0.10·table_f1`, `table_f1 = None` only when *both*
sides lack tables, weights renormalised over present components
(`score.rs:211-217`). Token edit is word-level Levenshtein (two-row
DP, verified by port). Heading/link/table extractors are the simple
parsers the plan describes.

**Unit vectors: mostly real pins, not vacuous.** Porting the scorer
to Python reproduces every asserted value:

| Vector | Claimed | Port result |
|---|---|---|
| identical | composite 1.0 (±1e-9), table 1.0, leakage 0 | 1.0 / 1.0 / 0.0 ✓ |
| heading flip `##`→`###` | `heading_f1 == 0.5` exact | 0.5 exactly (1 of 2 headings matched) ✓ |
| dropped table | `table_f1 == 0.0`, composite < 0.95 | 0.0; composite 0.5875 ✓ |
| link corruption | `link_f1 == 0.0` | 0.0 ✓ |
| origin stripping | composite 1.0 | 1.0 ✓ |
| no-table renormalise | `table_f1` none, composite 1.0 | ✓ |
| inserted boilerplate | leakage > 0, 0.5 < composite < 1 | leakage 0.0714, composite 0.9286 ✓ but inequality-only (weakest vector) |

**Defects found by the port (fix before baselining):**

1. **Boilerplate leakage is non-monotonic.** Implementation
   (`score.rs:218-227`) adds each marker's token count **once** if the
   marker substring appears anywhere, then divides by produced-token
   count. Repeating the leaked boilerplate ×3 in the port *drops*
   measured leakage 0.0714 → 0.0238. A page leaking its footer on
   every block scores better than one leaking it once. The plan
   (§3.2) defines leakage as the fraction of produced tokens covered
   by markers — occurrence-counted, not presence-counted.
2. **Leakage is never gated.** `boilerplate_leakage` appears nowhere
   outside `score.rs` (grep): suites publish it per page but no gate
   row, warning or aggregate consumes it, contrary to plan §3.2
   ("listed in methodology… per-class warning").
3. **Both-empty F1 = 1.0 inflates empty output.** `multiset_f1`
   returns 1.0 when both sides are empty, so a golden with no
   headings/links scored against *empty* produced markdown composites
   at **0.444**, not ~0 (port-verified). Suites classify empty
   markdown as `parse_failure` but still push its composite into the
   scored mean (`suites.rs:144-152`). All 14 slice-1 goldens have
   headings and links, so this does not bite yet; it will for
   link-free classes.
4. Minor parser artefacts (symmetric both sides, so mostly harmless):
   image embeds count as links; headings inside fenced code
   count as headings; empty table cells are filtered before scoring.
5. Deviations documented in-code (accepted): NFC normalisation
   deferred (recorded in limitations — corpus is ASCII by
   construction, verified: goldens contain only em-dashes beyond
   ASCII, no combining marks). Undocumented minor: blank-line
   collapse triggers at ≥2 blank lines (`score.rs:53`), plan said ≥3;
   applied to both sides so scores are unaffected.

Edge cases that are correct: empty-vs-empty = 1.0 (by convention),
produced-only table → `table_f1 = Some(0.0)` (port: composite 0.525),
no-table renormalisation weighting.

## 2. Corpus (`bench/corpora/`)

**Counts (recomputed):** 16 manifest pages; by class
static-article ×3, docs ×3, listing-template ×3, product-jsonld ×2,
pagination ×3, spa-lazy-load ×1, js-click ×1. Scored 14, held-out
scored 3 (`static-guide`, `docs-api`, `listing-b`), render-required
2. `render_required` flag consistent with `expected` on all rows.
No HTML file on disk is unmanifested and vice versa. Against plan
§2.2 v0.0 targets (32 scored; pagination 4 chains × 3; auth-wall,
hostile-redirects, hostile-content, robots-variants classes): those
five classes have **server routes but no manifest pages**, so no
suite exercises them — the fidelity suite's expected-outcome branch
(`suites.rs:178-193`) is currently dead code paths.

**Hashes: all match.** Every manifest page sha256 and all 30 ledger
sha256 values recompute identically (Python `hashlib`). Ledger
artefacts = 16 pages + 14 goldens, no duplicates, no orphans; the
legacy `toy_title.golden.txt` is correctly outside the ledger (Phase 0
plumbing, still PR-tested).

**Ledger JSON: complete.** All 30 entries carry all 11 plan fields
(`id, artefact, source_type, origin, licence, permission_basis,
captured_at, robots_status_at_capture, redistribution, sha256,
takedown`); all `hand-authored` / `allowed`; `captured_at: null` is
correct for authored fixtures. **Validator: partial** —
`LedgerEntry` (`manifest.rs:65-78`) deserialises only 5 fields;
serde silently drops the other 6, so a future entry missing
licence/robots/takedown would pass validation. The validator does
enforce: hash match per entry, `allowed` redistribution, page→ledger
resolution, page hash match, scored-page golden existence.

**Goldens: intent-consistent, but shallow.** All 14 pairs were read:
goldens contain exactly the `<main>` intent (boilerplate header/
footer excluded, JSON-LD script content excluded, links absolutised
to the replay base `https://fixture.nyx.test/`), with no extractor
quirks copied in — consistent with intent authorship. Caveat: every
page shares the identical skeleton (same nav/footer strings, same
`<main>` structure), so the corpus cannot distinguish a real
extractor from one tuned to this skeleton, and first-nightly scores
will likely be ≈1.0 across classes. Held-out accounting is real
(separate `held_out_mean`/`tuning_mean` aggregates, `--exclude-held-out`
flag) but held-out pages are the same skeleton with different prose —
separation in name and arithmetic, weak in adversarial value. Plan
§2.2's caveat ("guards only against accidental hard-coding") applies
verbatim; README does not overclaim beyond this.

## 3. Fixture server v1 (`bench/fixture-server/server.py`) — live evidence

Run locally (ephemeral and pinned modes), probed by `http.client`
(persistent connections) and `curl`:

- **Port line:** first stdout line `NYX_FIXTURE_PORT=<n>` parseable
  (`sed` extraction in bench.yml works); bind port 0 confirmed
  (40081, 40349, 42743… across starts).
- **Keep-alive:** HTTP/1.1, `Content-Length` correct on *every* GET
  response probed (healthz, static, `/gen`, 302s with CL=0, auth 401,
  hostile/big CL=11000046 exact), `Cache-Control: no-store`
  everywhere, no `Last-Modified` header anywhere, connection reused
  across sequential requests (`will_close=False`). `curl` two-URL
  invocation reuses one connection ✓.
- **Exceptions:** `POST`/`HEAD` fall through to stdlib 501 — CL is
  present (357) but `Connection: close` and no `Cache-Control`.
  Immaterial to the GET-only engine path; note only if a future suite
  POSTs the auth-wall form.
- **`/gen` determinism:** `/gen/host-a/1` sha256-prefix `0c706acf…`
  identical within a run, across a server restart, and (integer-only
  SplitMix64 + FNV, no `random`/`hash()`) independent of Python
  version. `/gen/host-a/2` and `/gen/host-b/1` differ ✓. Malformed
  `/gen/`, `/gen/host-a/x`, unknown paths → 404 with correct CL.
- **Dynamic routes:** `/redir/chain/2` → `…/1` → `…/0` →
  `/gen/chain/0` (curl: 200, 3 redirects) ✓; `/redir/loop` → 302
  self ✓; `/auth-wall` → 401 with sign-in form ✓; `/hostile/meta` →
  200 with meta-refresh to 169.254.169.254 + marker text ✓;
  `/hostile/big` → exact 11,000,046 bytes ✓.
- **Static safety:** `/` serves `index.html`; `/docs/` → 404 (no
  directory listing anywhere probed); `/%2e%2e/%2e%2e/etc/passwd` →
  404 (`relative_to` guard works after `unquote`) ✓; served bytes
  sha-match the manifest.
- **Robots modes:** static (committed file, `Allow: /`),
  `disallow-private`, `crawl-delay` (5), `disallow-all`, `allow` —
  all byte-exact across restarts/multi-instance starts ✓.

Server verdict: **delivered as planned (§2.5 items 1–7)**, the
strongest part of the slice.

## 4. Nightly wiring (`.github/workflows/bench.yml`) and gate semantics

- **Correct:** cron `17 3 * * *` (03:17 UTC as planned),
  `workflow_dispatch`, `permissions: contents: read`,
  `cancel-in-progress: false`, `ubuntu-latest`, upload-artifact with
  `retention-days: 30` under `if: always()`, methodology appended to
  `$GITHUB_STEP_SUMMARY` (with a no-methodology fallback line),
  fixture-server stopped under `if: always()`. YAML parses; two jobs
  × `timeout-minutes: 30`.
- **Null-baseline semantics: honest.`regression_gate`
  (`suites.rs:242-273`) with `overall_mean: null` yields tier
  `warning` / verdict `warn` / exit 0 — the job step named "blocking
  vs committed baseline" cannot fail on score until a baseline is
  committed, exactly the plan's report-only first run. Two caveats:
  (a) once baselined, *any* decrease blocks (`>= baseline` only) —
  plan §3.1 bands (>0.02 warn, >0.05 block) are not implemented, and
  `per_class`/`held_out_mean` in `baselines.json` are deserialised
  into nothing (`Baselines` struct reads only `overall_mean` +
  informational `per_class`); fix the bands **before** committing
  the first baseline or the first extractor refactor reds the nightly
  on a 0.001 wobble. (b) `git_sha` is always `"unknown"` in CI —
  `suites.rs:36` reads `NYX_GIT_SHA`, which bench.yml never sets;
  methodology artefacts will lack the very provenance §1.5 requires.
- **Scrape-smoke: real CLI path, correctly wired.** Job builds
  `-p nyx-cli` (binary `nyx` ✓), starts the server, extracts the
  ephemeral port exactly as §2.5 specifies, passes
  `--binary ./target/release/nyx`; the suite spawns
  `nyx scrape <url> --json --allow-private-host 127.0.0.1
  --allow-private-reason …` per scored page (14 ≤ `.take(20)`) and
  classifies from the JSON `status`/`markdown` fields and the CLI's
  `scrape failed [<code>]` stderr contract (`suites.rs:359-387`,
  matches `nyx-cli` main.rs format and `scrape_error_code` mapping).
  Blocking gate = all-pages-200-with-markdown. Sound as written.
- **Deviations/minor:** health-wait loops fall through silently after
  30 tries (smoke then fails opaquely instead of at startup);
  `Cargo.lock` is absent at HEAD (deleted in `5deb4eb`), so both
  bench jobs take the fresh-resolve fallback — consistent with
  `rust.yml`'s current pattern, but the first bench run cannot be
  `--locked`-reproducible until the generated lock is committed
  through the existing artefact process; dispatch `profile` offers
  only `nightly` (weekly/exit profiles deferred with their suites —
  declared in README/yml comments).

## 5. Gaps vs plan sequencing (§4.1/§4.4) — declared vs silent

Declared absent (honest): throughput/crawl/soak/competitor suites,
render-subset scoring — stated in `bench/harness/src/lib.rs`, README
and bench.yml header; plan §4.4 steps 2–6 remain future work.

**Silently missing slice-1 items:**

1. **Server-ceiling suite** (plan §4.1 item 5 + §3.3 preflight): no
   subcommand exists; README's absent-list does not mention it. The
   server is proven keep-alive-correct by hand (§3 above) but the
   ≥120 pps ceiling is unmeasured — the week-one de-risk the plan
   wanted has not happened.
2. **100k generator** (plan §4.1 item 7, §2.3): no
   `generate_fixture.py`, no `fixture100k.expected.json`, bench.yml
   generates nothing. `/gen` routes exist and are deterministic,
   but the reachable-set/hash validation that makes criterion 3
   checkable is absent.
3. **Corpus shortfall vs plan v0.0** (14 scored vs 32; five classes
   routeless-in-manifest): counts are accurately reported in README,
   but `PHASE1.md`'s tracker still says "NyxBench v0 nightly:
   fidelity + throughput floors" without noting throughput is not
   yet in the nightly. Recommend a run-log line when slice 1 lands
   in CI (plan §6 checklist item).
4. **Published gate configs** (`configs/*.json`, plan §1.4): absent;
   thresholds (0.90 quality bar, regression rule) are literals in
   `suites.rs` and unhashed in results.
5. **Failure artefacts** (plan §1.2 `--keep-artefacts`): `write_run`
   emits no produced-markdown artefacts on failure, so the first
   red nightly will show scores without diffs to review.

## 6. Smallest fixes before first CI run (ordered)

**P0 — first CI will hit these:**

1. Remove unused `load_manifest` import (`suites.rs:14`) — the repo
   lint job runs `cargo clippy -- -D warnings`; as written this is a
   certain lint failure (nightly's plain `cargo build` would only
   warn). One-line fix.
2. Set `NYX_GIT_SHA: ${{ github.sha }}` in both bench jobs (one env
   line each) so artefacts carry provenance.

**P1 — before committing the first baseline:**

3. Fix leakage to occurrence-counted tokens; add a leakage gate row
   (any scored page > 0 → per-class warning, per plan §3.2) or
   explicitly defer with a limitation note. Add unit vectors:
   repeated-leakage monotonicity, empty-produced vs heading-less
   golden.
4. Implement regression bands (warn > 0.02 drop, block > 0.05) and
   read `held_out_mean` in the gate, or amend the plan to bless the
   strict rule — do not baseline under accidental semantics.
5. Add the missing ledger fields to `LedgerEntry` and validate
   presence (licence/permission/robots/takedown non-empty).
6. Fail the bench.yml health-wait steps if the port line/health
   never appears (exit 1 with the captured stderr), instead of
   falling through to an opaque smoke failure.

**P2 — declare or deliver (next slice):**

7. Add `server-ceiling` suite + nightly step, or add it to README's
   absent-on-purpose list with a target slice.
8. Land `generate_fixture.py` + `fixture100k.expected.json` +
   hash-assertion step, or declare deferred in README.
9. Commit the CI-generated `Cargo.lock` (existing repo process) so
   bench runs become `--locked`; add manifest rows for
   auth-wall/hostile/robots classes now that routes exist, so the
   expected-outcome taxonomy branch is exercised.
10. `PHASE1.md` run-log entry stating exactly what the nightly runs
    post-slice-1 (plan §6).

**Overall:** merge-worthy as an honest, well-reported partial
nightly — fidelity-replay (report-only until baselined) plus a real
CLI smoke, over a corpus whose hashes, ledger and goldens all
reproduce. Do not declare NyxBench v0 "nightly gates live" for
criteria 1–3 until the competitor/throughput/crawl slices land
(plan §4.4), and do not commit baselines until P1 items 3–5 land.
First CI run will otherwise be green-but-report-only on fidelity,
which is the correct behaviour — provided P0 item 1 does not red
the lint job first.
