# Security review — `nyx-fetch` SSRF guard, `nyx-render` skeleton, CLI `scrape` wiring

- **Commit reviewed:** `d0f3d85103db170d08065302b76ae6cce2f5efdd` (HEAD at review time)
- **Date:** 13 December 2026
- **Scope:** read-only review of design as written (CI status excluded, per brief).
  Files: `crates/nyx-fetch/src/lib.rs`, `crates/nyx-render/src/lib.rs`,
  `crates/nyx-cli/src/lib.rs`, `crates/nyx-cli/src/main.rs`, plus
  `crates/nyx-crawl/src/lib.rs`, `crates/nyx-iface/src/lib.rs`,
  workspace `Cargo.toml` where they bear on the above.
- **Normative sources:** `docs/planning/05-engineering/security-and-compliance.md`
  (cited as *sec*), `docs/planning/03-specs/api-spec.md` §1/§5/§8/§10 (cited as *api*),
  `docs/planning/03-specs/data-model.md` L211 (robots mechanics),
  `docs/planning/03-specs/product-spec.md` L144 (FR-4 politeness), repo-root `AGENTS.md` traps.
- **External check:** reqwest `resolve_to_addrs` port-0 / hostname-retention and
  total-timeout semantics verified 13 Dec 2026 via Context7 (`/seanmonstar/reqwest`):
  port `0` means “conventional scheme port”, an explicit URL port always wins, and the
  override is a DNS-resolution-stage override — the URL hostname is unchanged, so TLS
  verification still runs against the original hostname.

## Verdict

**Conditional NO-GO for Phase 1 exit** on the fetch slice as written.

The default (non-`allow_private`) fetch path for ordinary DNS names is structurally
sound: resolve-once, reject-any-private/mixed, pin, manual redirects with per-hop
revalidation, same parsed `Url` object used for the decision and the request.
I found no trivial rebinding bypass for a normal hostname.

Phase 1 exit is nevertheless blocked by: (a) the latent, ungated Chromium
`navigate` capability with `--no-sandbox` and no filtering proxy; (b) blanket,
un-audited `allow_private_hosts` / robots-override booleans with no grant, reason,
or per-host scope; (c) an incomplete special-use IP deny list (`0.0.0.0/8` et al.);
(d) unverified pin-hit behaviour for non-canonical hosts, where a pin miss silently
falls back to a second, unvalidated resolution inside reqwest; (e) robots failures
cached as allow-all for 6h with an unbounded robots body read; (f) no single
fetch deadline (DNS pre-resolution is untimed; the 20s budget resets per hop and
per robots fetch); and (g) `source_trust` stripped in the default CLI output mode.
Items (a)–(g) are enumerated as must-fixes at the end.

Severity scale: Critical / High / Medium / Low / Info, judged on impact ×
exploitability (not fix difficulty). Where reachability is currently limited to a
library API or an unwired adapter, the finding says so explicitly.

---

## 1. SSRF correctness

### What is correct (keep)

- Entry scheme allow-list http/https (`nyx-fetch/src/lib.rs:402-406`) and the same
  check after every redirect join (`:472-476`). `file:`, `gopher:` etc. are rejected.
- Manual redirects (`Policy::none()`, `:346`), and **every hop** loops back through
  resolve → `check_resolved_ips` → robots → pinned request (`:409-447`). A redirect to
  `169.254.169.254`, `fd00:ec2::254`, or a `localhost` name is blocked *before* any
  connection to it, because the check precedes both the robots fetch and the main
  request, and the robots fetch reuses the already-validated address slice (`:429`).
- Mixed public/private answers reject the whole set (`:185-191`, tested `:581-589`);
  empty answers reject (`:180-184`, `:331-335`).
- Decisions are taken on the parsed `reqwest::Url` and the request is built from the
  same object (`client.get(current.clone())`, `:447`). This is the right pattern: it
  defeats `@` userinfo confusion (`https://expected@127.0.0.1/` parses host = the
  loopback literal and is blocked), backslash/tab URL confusion, and
  protocol-relative redirect tricks, because request and check can never disagree
  about the host. Cloud-metadata hostnames (`metadata.google.internal`) are caught
  by resolved-IP checks rather than a name blocklist — correct layering.
- IPv4-mapped IPv6 (`::ffff:127.0.0.1`) is unwrapped and checked (`:139-140`, tested `:565`).
  CGNAT `100.64.0.0/10` and `192.0.0.0/24` are explicitly blocked (`:159-160`).

### F-01 — Incomplete special-use deny list: `0.0.0.0/8`, `240.0.0.0/4`, benchmarking ranges — **Medium-High, must-fix**

`is_private_v4` (`:152-161`) blocks loopback, RFC1918, link-local, multicast, the
exact unspecified address, broadcast, CGNAT and `192.0.0.0/24`, but **not**:

- `0.0.0.0/8` (“this network”): only `0.0.0.0` itself is caught by `is_unspecified()`.
  `0.0.0.1`, `0.1`, `0.0.1` are not flagged. WHATWG parsing normalises `http://0.1/`
  to `0.0.0.1`; on Linux, destinations in `0.0.0.0/8` are commonly delivered to the
  local host, so services bound to `0.0.0.0` become reachable through a checked-as-
  “public” address. This is a classic SSRF filter omission.
- `240.0.0.0/4` reserved (excluding the already-blocked broadcast), `198.18.0.0/15`
  benchmarking, and the documentation ranges (`192.0.2.0/24`, `198.51.100.0/24`,
  `203.0.113.0/24`) — none flagged. Documentation/benchmarking ranges are not
  globally reachable and are used internally in labs; treating them as public web
  targets is wrong even where it is not directly exploitable.

Fix direction: implement the IANA IPv4 special-purpose registry as an explicit
deny-by-default list for non-global ranges, independent of the `allow_private`
grant (see F-03). Add `0.0.0.1`, `0.1`, `240.0.0.1` to the unit corpus at `:553-578`.

### F-02 — Pin-miss fallback: `resolve_to_addrs` only overrides matching names — **Medium-High (unverified), must-fix**

`pinned_client` pins by hostname string (`:344-350`). In reqwest the override map is
keyed by the lower-cased domain; a name that does not match the override entry is
resolved normally by reqwest’s own resolver — i.e. a **second, unvalidated DNS
lookup**, reopening exactly the rebinding window the design exists to close
(*sec* L45: “no re-resolve TOCTOU”).

For ordinary names the key is produced from `Url::host_str()` (`:410-413`) and
reqwest derives its connection name from the same parsed URL, so they should agree.
The risk concentrates where the string handed to `resolve_to_addrs` might not be
the string reqwest looks up:

- trailing-dot FQDNs (`example.com.`);
- non-canonical IP literals if any survive `Url` normalisation (decimal/octal/hex/
  short forms — see F-04);
- IPv6 zone identifiers (`[fe80::1%25eth0]`);
- underscore / single-label hosts subject to search-domain expansion;
- IDNA/punycode boundaries (likely safe: the `url` crate punycodes before
  `host_str()`, and reqwest sees the same ASCII form).

There is **no test** proving a pin hit for any of these forms, and no defence in
depth if a pin misses. Two acceptable closures before Phase 1 exit:

1. Preferred: give reqwest a custom fail-closed `dns_resolver` for the per-request
   client that returns the validated addresses *only* for the expected canonical
   host and errors for every other name. Pin misses then fail instead of falling
   back. (A fresh client is already built per request, `:339-352`, so this is cheap.)
2. Or: keep `resolve_to_addrs` but add conformance tests that assert the connected
   peer address equals a validated address for a corpus of host forms, and reject
   any host that is not canonical (see F-04).

Port handling is **not** a finding: mapping pinned ports to `0` (`:344`) is correct
reqwest usage — the URL port wins, otherwise the scheme default applies (Context7
check above). Do not “fix” this.

### F-03 — `allow_private_hosts` is a blanket, unaudited boolean — **High if exposed; Medium at HEAD, must-fix before any agent/server surface**

Evidence: field at `:42-44` (“every use must be grant-scoped at the surface” — a
comment, not code); `check_resolved_ips` skips *all* checks when true (`:185-191`),
including unspecified/multicast/broadcast/reserved; the CLI library exposes it as a
plain `bool` parameter (`nyx-cli/src/lib.rs:24,30`) and its own test passes `true`
for a loopback fixture (`nyx-cli/src/lib.rs:158`).

Deviations from *sec* L14 (“`allow_private_hosts` needs `net:private` + reason,
audit-stamped pre-execution”), L46, L126 (“`net:private` + per-job
`allow_private_hosts` + reason | Audit-stamped before execution”), and *api* L262
(`--allow-private-host <host>… --allow-private-reason "…"`):

- No grant check, no reason, no audit stamp anywhere in the fetch/CLI slice.
- Scope is **global to the fetch**, not per-host: an allowed private host A that
  redirects to a *different* private host B (e.g. metadata) is followed, because
  the loop re-checks only the same boolean (`:419`). The spec’s CLI shape is
  per-host (`--allow-private-host <host>`), which would block B.
- When true, even always-deny classes (unspecified, multicast, broadcast, `0/8`
  after F-01 fix) are admitted — broader than the L126 grant text
  (“private, loopback or link-local hosts”).

Current reachability mitigates severity today: the shipped binary hard-codes
`false` (`nyx-cli/src/main.rs:173` passes `false`; `--allow-private-host` flags do
not exist in the clap definition, `main.rs:32-44`). But `nyx_cli::scrape_url` and
`FetchOptions` are public library surfaces; the first server/MCP wiring that copies
this bool becomes an unauthenticated SSRF-to-anything switch for whoever can set it.
Must-fix before Phase 1 exit: replace the bool at every surface with a grant-scoped
value (host-scoped allow-list + reason + audit hook), keep exact-class denies
unconditional, and re-authorise **per redirect host**.

The same defect applies to `respect_robots: bool` (`:40-41`) vs *sec* L127
(`robots:override` + reason + attestation, pre-execution audit). Default `true`
(`:59`) is correct; the override path is ungated.

### F-04 — Non-canonical IP literal encodings rely on implicit normalisation; no tests — **Medium, must-fix (tests + canonicalisation)**

Considered forms: `http://2130706433/` (decimal 127.0.0.1), `http://0x7f000001/`
(hex), `http://0177.0.0.1/` (octal), `http://127.1/`, `http://127.0.1/`, `http://0/`,
`http://2852039166/` (decimal 169.254.169.254), `http://0xa9fea9fe/`,
`http://[0:0:0:0:0:ffff:127.0.0.1]/`, `http://[::ffff:7f00:1]/`.

Assessment, honestly stated: the likely outcome today is **safe but unproven**.
The `url` crate implements WHATWG IPv4 parsing, which normalises decimal/octal/
hex/short forms to dotted quads in `host_str()`. Even if a short form survived as
a string, `resolve_host` calls `tokio::net::lookup_host` (`:327`), whose system
resolver interprets the same forms and returns a concrete `127.0.0.1` socket
address, which then fails `check_resolved_ips`. The request is also made from the
same normalised `Url` object. So protection currently depends on three components
agreeing — `url` normalisation, system-resolver interpretation, reqwest pin
matching (F-02) — with **zero regression tests for any of these inputs** (the only
literal test is canonical `127.0.0.1`, `:621-626`).

Required closure: (i) use `Url::host()` (`Host::Ipv4/Ipv6/Domain`) instead of
`host_str()` string re-parsing in `resolve_host` (`:323-326`), so numeric hosts are
checked as typed IPs before any resolver is consulted; (ii) add the corpus above
(including decimal metadata `2852039166`) as tests asserting `SsrfBlocked`.
IPv6 zone IDs: `host.parse::<IpAddr>()` fails on `%zone`, after which
`lookup_host` behaviour with `%25eth0` is platform-dependent; explicitly reject
`%` in hosts (link-local zones are blocked anyway under default policy — this is a
determinism/hardening fix, **Low** on its own).

### F-05 — IPv6 embeddings beyond v4-mapped: 6to4 / NAT64 / Teredo / site-local — **Low-Medium, hardening**

Handled: loopback, unspecified, multicast, ULA `fc00::/7`, link-local `fe80::/10`,
v4-mapped (`:136-169`). Not flagged: IPv4-compatible `::127.0.0.1` (deprecated
form; `to_ipv4_mapped()` does not cover it), 6to4 `2002::/16` (embeds a v4 in
hextets 2–3), NAT64 `64:ff9b::/96` and local-use NAT64 (embeds a v4; reachable
metadata v4 via a translator *if* the network runs one), Teredo `2001::/32`, and
deprecated site-local `fec0::/10`. Exploitability requires a network actually
translating/routing those forms (default Linux/macOS installs generally do not),
so this is hardening, not a Phase-1 blocker — but a one-line deny for
`64:ff9b:1::/48`, `2002::/16` embeddings of private v4s, and `fec0::/10` is cheap
insurance. Documentation range `2001:db8::/32` should join the always-deny list
with F-01.

### F-06 — Redirect downgrade and other permissive-but-specified behaviours — **Low, hardening**

- **https→http downgrade is followed silently** (`:458-477` allows any
  http/https combination). *sec* L50 specifies only “scheme allow-list
  (http/https only)”, so this is not a spec deviation. Impact is bounded: no
  cookies or auth headers are carried by this layer, and a MITM cannot forge the
  trusted origin’s redirect. Residual risk: query strings (potentially sensitive)
  transmitted in cleartext to the downgrade target. Optional hardening: block or
  warn on https→http when the URL carries a query, or log the downgrade hop.
- **Any port on a public IP is fetchable** (port from URL, `:414`). Consistent with
  spec (only private *hosts* are gated), but note the fetcher is then a public
  port-probing oracle; acceptable for a scraper, worth a sentence in operator docs.
- **URL userinfo is forwarded** by reqwest to the pinned host (Basic auth derived
  from the URL), and `final_url` retains userinfo (`:118,530` →
  `nyx-cli/src/lib.rs:57-58`). The `@` *confusion* class is safe (see above); the
  residual issues are credential-shaped URLs flowing into results/logs. Low;
  redact userinfo when serialising results.
- Redirect statuses `300–399` except 304 are followed when `Location` exists
  (`:458`), including deprecated 305/306. Harmless here because every hop is
  revalidated; note only.

### F-07 — `nyx-render` navigate: no SSRF policy at all, `--no-sandbox` unconditional — **High (latent), must-fix before navigate is wired**

`ChromiumCdpRuntime::navigate` (`nyx-render/src/lib.rs:169-185`) opens any string
URL in Chromium with no scheme check, no IP/redirect/subresource policy, no
filtering proxy, and no DoH control. Launch forces `.no_sandbox()` (`:127`).
Once launched, `capabilities.navigate = true` is claimed (`:141-144`).

This directly contradicts *sec* L46 (“Chromium never resolves freely — all traffic
traverses the Nyx filtering proxy (or CDP Fetch interception, fail-closed) …
allowing http/https navigation schemes only”) and L105-106 (render-path SSRF must
be tested in CI). Chromium does not inherit the fetch guard. A hostile page then
gets free DNS, private-range and metadata access from the browser process, plus
subresource/worker/WebSocket egress — with the Chromium sandbox disabled,
compounding browser-exploit impact.

Reachability today: **not reachable from `nyx scrape`** — the CLI deliberately
does not wire rendering (`nyx-cli/src/lib.rs:6-9`, `main.rs:169-170` comment) and
honestly reports that in `usage.render_reason`. The test navigates `about:blank`
(`nyx-render/src/lib.rs:216`). Severity is therefore rated High-latent rather than
Critical-live. Phase-1-exit condition: either keep `navigate` capability `false` /
`unlaunched`-only until the filtering proxy (or CDP Fetch interception, fail-closed)
exists, or implement that proxy plus scheme allow-list before any caller can
navigate to an untrusted URL. `--no-sandbox` should be container-gated and
documented as a risk acceptance, not unconditional. The adapter correctly avoids
mandatory downloads (`:121-125`) — keep that.

Credit where due: the trait skeleton fails honestly when unlaunched
(`:177-178`, tested `:200-205`), and capabilities default false (`:110-119`).

---

## 2. Pinned-IP + TLS/SNI, and proxy behaviour

### F-08 — TLS/SNI interaction correct as written — **Info (positive), with one caveat**

`pinned_client` (`:339-352`) does not touch TLS settings: no
`danger_accept_invalid_certs`, no `danger_accept_invalid_hostnames`, no SNI
disable. Per the Context7 check (see header), `resolve_to_addrs` is a DNS-stage
override; the URL hostname is unchanged, so rustls SNI and certificate hostname
verification run against the original host (for IP-literal URLs, against the IP —
an IP-SAN cert is required). Pinning therefore does **not** weaken TLS: an attacker
who poisons DNS answers already fails at the IP check, and one who controls a
validated public IP still needs a valid cert for the hostname. This satisfies
*sec* L45 verbatim. Caveat: the workspace enables reqwest features `rustls,http2`
with default-features off (`Cargo.toml:54`); confirm in CI (`cargo tree -e features`)
that no other workspace member unifies a weaker TLS configuration into the build —
only `nyx-fetch` declares reqwest directly today, but feature unification is a
build-graph property, not a manifest-reading property.

### F-09 — `.no_proxy()` correctly protects the pin, silently bypasses operator proxies — **Low-Medium, spec-deviation/hardening**

`.no_proxy()` (`:350`) disables reqwest proxy use including environment proxies.
Security effect on the fetch path is positive and necessary: going through a proxy
would move DNS resolution to the proxy and defeat pinning (the exact rebinding
hole). It also stops a hostile deployment environment from redirecting fetches
through an attacker proxy via `HTTP_PROXY`.

Deviation: *sec* L41 and L118 list operator-configured proxies as legitimate
egress (“Proxies: traffic metadata is visible to the proxy operator. Each row is
off unless the operator enables it”). As written, an operator who configures a
corporate egress proxy gets silent direct connections instead — bypassing their
DLP/logging controls. This is a policy deviation, not an SSRF hole. Options:
document “fetch path never uses proxies (by design, SSRF pinning)” loudly, or
support an explicit Nyx proxy setting that fails closed unless the proxy itself is
trusted to resolve (in which case pinning semantics must be re-thought). Note the
spec’s filtering-proxy requirement applies to the **render** path (F-07); the fetch
path silently going direct is the inverse deviation. Hardening/documentation item,
not a Phase-1 blocker, provided it is documented before operators rely on it.

Also positive, worth stating: a fresh client per request with no cookie store
means no cross-principal cookie bleed (*sec* L51-52 not yet implemented, but also
not violated) and no pooled-connection TLS confusion across redirect hosts.

---

## 3. Robots handling

### F-10 — Any robots fetch failure becomes allow-all, cached for 6h — **Medium (compliance/release-gate High), must-fix**

`fetch_robots` (`:354-379`): build error, send error, non-success status, or body
read error all yield `RobotsRules::default()` — empty rules, and `is_allowed`
returns `true` when nothing matches (`:283`) — which is then **inserted into the
cache for the full 6h TTL** (`:375-378`).

Consequences:

- HTTP 401/403 on `/robots.txt` (RFC 9309: complete disallow) → allow-all for 6h.
- 429/5xx/timeout/TLS failure (transient) → allow-all for 6h instead of a short
  negative cache or backoff.
- A hostile or flaky origin can deliberately fail its robots fetch to be crawled
  unrestricted — inverted incentives for a “polite by default” product
  (*sec* L88-89; note the spec’s own warning that the claim is “polite by default”,
  never “compliant” — the implementation currently doesn’t reliably reach even that).

This is not an SSRF hole (the main fetch remains pinned/checked), but it is the
single largest politeness/terms risk in the slice. Fix: status-aware handling —
2xx parse; 401/403 disallow-all; other 4xx allow; 5xx/429/transport errors allow
*transiently* with a short TTL (minutes) or fail the fetch politely; never cache a
failure for 6h. Redirects for robots.txt itself not followed (F-12) feeds the same
allow-all path.

### F-11 — Unbounded robots body read bypasses the size guard — **Medium-High, must-fix**

`resp.text().await` (`:367`) reads the entire robots.txt into memory with no
streaming cap. The main-body guard (max 10MiB, `:519-526`) does not apply (the
robots client is built by the same `pinned_client`, but the cap is enforced only
in the main loop). A server Nyx is merely *about* to fetch can return a
multi-gigabyte robots.txt at line rate; the total client timeout (`:347`) bounds
*time*, not bytes, so fast local/pipe bandwidth can allocate very large memory
within 20s. This is a memory-exhaustion path reachable before any size-guarded
fetch, via a URL the user asked Nyx to scrape — squarely in threat T2 (*sec* L15).
Fix: stream robots with a hard cap (≤512KiB is ample; Google’s public guidance
uses 500KiB) and treat overflow as a fetch failure per F-10 semantics, not as
allow-all-forever.

### F-12 — Robots parser semantics: wildcards, empty Disallow, group merging, redirects, IPv6 origin — **Medium, must-fix before crawl claims robots compliance**

- **Wildcards ignored** (`:270-284`): matching is `path.starts_with(prefix)`.
  Patterns containing `*` or `$` (e.g. `Disallow: /*.pdf$`, `Disallow: /tmp/*`)
  never match real paths → disallowed URLs are fetched. Percent-encoding is also
  unhandled (pattern `/café` vs encoded path, and vice versa).
- **Empty `Disallow:` blocks everything**: `("", false)` is pushed (`:240`);
  `starts_with("")` matches every path with length 0, and if it is the selected
  rule the path is denied. RFC 9309: empty Disallow means allow-all. Same class
  of bug for empty `Allow:`.
- **Ties and merging**: equal-length Allow/Disallow resolution is first-wins by
  file order (`:274-280`), not allow-wins; multiple groups for the same agent are
  not merged — only the first exact-token (else first wildcard) group is used
  (`:250-258`). `crawl-delay` with fractional values (`7.5`) silently drops
  (`:242`, `parse::<u64>`).
- **Robots redirects not followed**: the shared client has `Policy::none()`
  (`:346`) and `fetch_robots` never follows a 3xx, so a redirecting robots.txt
  degrades to F-10 allow-all. RFC 9309 expects up to 5 redirects to be followed
  (with the same SSRF revalidation the main loop already does well).
- **IPv6 literal origins are malformed**: the origin is string-formatted
  `format!("{}://{}:{}", scheme, host, port)` (`:422-427`). For an IPv6 host,
  `host_str()` yields `::1`, producing `https://::1:443/robots.txt` — an invalid
  URL, so the robots fetch always errors → allow-all cached (F-10). Main-fetch
  SSRF checks still run (they precede robots), so this is a politeness bug, not a
  bypass — but it means IPv6-literal targets are *never* robots-checked. Build
  the origin with the `Url` API instead of string formatting.

What works: per-hop robots recheck before fetching a redirect target
(`:421-444` runs at loop top), robots fetched from the same validated addresses
(no TOCTOU, `:429`), default respect (`:59`), honest UA (`:23`), 6h TTL plumbing
(`:29`, `data-model.md` L211) for the cached path.

### F-13 — Crawl-delay never reaches the frontier — **Medium, must-fix before Phase 1 crawl exit**

`RobotsRules::crawl_delay_secs()` exists (`:288-290`) and the frontier can consume
it (`Frontier::raise_host_delay_floor`, `nyx-crawl/src/lib.rs:162-168`, itself
unit-tested at `:288-296`). But **nothing connects them**: the fetch loop binds
rules locally, checks `is_allowed`, and discards everything else (`:428-443`);
`FetchOutcome` has no delay field (`:114-131`); the robots cache exposes no public
accessor (`:299-311`). Grep confirms zero callers of either
`raise_host_delay_floor` (outside its own test) or `crawl_delay_secs()`.
This violates `data-model.md` L211 (“a robots `Crawl-delay` raises the per-host
delay floor”) and product-spec FR-4 (L144). The crawl driver does not exist yet
(`nyx-crawl/src/lib.rs:14-15`), so this is a wiring obligation for that slice, but
it must be a Phase-1-exit gate item, not a discovery later. Note also the frontier
implements a fixed delay with no jitter and no per-host concurrency cap
(FR-4: cap 2, min 1s, jitter) — current frontier is the deterministic core only
(`:134-138` says so honestly).

### F-14 — Robots cache key/TTL weaknesses — **Low-Medium, hardening (one must-fix-adjacent)**

Cache key is the origin string `scheme://host:port` (`:422-427`, `:295-297`):

- **User-Agent not in the key**: rules parsed for the first caller’s UA are reused
  for other UAs sharing a cache (`fetch_url_with_cache`, `:395-399`). A
  `*`-only parse can thus authorise a path forbidden to a specific bot token, and
  vice versa. Include the selected UA token in the key.
- **Unbounded growth**: entries are inserted per origin and only replaced on
  refetch of the same origin (`:375-377`); expired entries linger, and a crawl
  touching attacker-chosen unique hosts (redirect chains create origins) grows the
  map without bound for the life of a long-running `serve`. Cap size / evict
  expired-on-insert.
- **`fetch_url` throws away its cache** (`:388-391`), so the shipped CLI scrape
  path refetches robots on every invocation (one URL per process — minor), and
  the crawl driver *must* thread a shared cache. Document/test that obligation;
  the current API shape (`&mut` cache) also forces serialisation in future async
  drivers.
- Correct behaviours: scheme+port separation is right; failures are the F-10
  problem, not a keying problem.

---

## 4. Resource exhaustion

### F-15 — No single deadline: DNS untimed, budget resets per hop and per robots fetch — **Medium, must-fix**

- `resolve_host` (`:323-337`) awaits `tokio::net::lookup_host` with **no timeout**.
  `FetchOptions.timeout` is only handed to reqwest (`:347`). A hanging resolver
  (unresponsive upstream, slow search-domain chain) stalls the fetch indefinitely
  — repeated per redirect hop.
- reqwest’s `.timeout()` is a *total per-request* budget from connect start to
  body completion (Context7 check). Because a fresh client is built for the
  robots fetch and again for the main fetch, on every hop, the effective bound is
  roughly `(robots + main) × (max_redirects + 1) + unbounded DNS` — for defaults,
  up to ~11 × 40s plus DNS, against a spec’d per-page `timeout_ms` of 20s
  (*api* L176). Worst-case wall-clock per URL is an order of magnitude over the
  advertised budget, and crawl politeness/budget accounting downstream will be
  built on the false 20s assumption.
- `timeout_ms` is uncapped at the CLI library layer (`timeout_ms.max(1)`,
  `nyx-cli/src/lib.rs:29`): a future surface passing `u32::MAX` gets a ~49-day
  timeout. The shipped binary hard-codes 20_000 (`main.rs:173`), so this is a
  library-hardening item.

Fix: compute one deadline at fetch entry; wrap `resolve_host` in the remaining
budget; pass the *remaining* duration to each `pinned_client` (robots and main);
cap `timeout_ms` at surfaces (e.g. ≤120s unless owner-configured).

### F-16 — Size guard: streaming loop correct, but spec’d truncation/content-type semantics absent — **Low-Medium, deviation**

The chunk loop is race-free **as a memory bound**: length is checked *before*
extending (`:520-525`), and `Content-Length` is rejected up front when present
(`:511-517`). With no `Content-Length`, a lying/chunked server still cannot exceed
`max_bytes` in the held `Vec`. Two caveats:

- Deviation from *sec* L47-48: the spec requires “streamed truncation + honest
  `truncated: true` flags” and content-type limits. The implementation hard-errors
  `TooLarge` and has no truncated flag or fetch-layer content-type gate. Failing
  closed is defensible, but it is not the spec’d behaviour; either implement
  truncation-with-flag or amend the spec (see §6 table). Note: with
  default-features off and only `rustls,http2` features requested
  (`Cargo.toml:54`), no gzip/brotli decompression is expected, so no
  decompression bomb — confirm resolved features in CI per F-08 caveat.
- Memory is still `max_bytes` (10MiB default, `:26`) per concurrent fetch plus a
  lossy-UTF8 copy in the CLI (`nyx-cli/src/lib.rs:34`). The fetch API imposes no
  concurrency bound; callers must. Hardening: document or semaphore.

### F-17 — Redirect bound arithmetic correct; accounting incomplete — **Low**

`requests` increments per main request (`:454`); on a redirect response the loop
errors when `requests > max_redirects` (`:459`). Tracing `max_redirects = 10`:
the 10th request’s redirect is followed, producing the 11th request; a redirect
on the 11th errors. That is exactly “10 redirects followed” — correct, including
`max_redirects = 0` (first redirect errors). Loops are therefore bounded even for
self-redirect cycles. Incomplete accounting: robots fetches are never counted
(`FetchOutcome.requests` doc claims “1 + redirects followed”, `:129-130`), and
redirect bodies are dropped unread (bandwidth, not memory). See F-19 for the
usage knock-on.

### F-18 — Conditional-GET validators leak across redirect hops — **Low-Medium, must-fix (small)**

`If-None-Match` / `If-Modified-Since` from `FetchOptions` are attached to **every**
hop’s request (`:448-453`), including cross-host redirects. Effects: (i) the
origin’s ETag is disclosed to third-party redirect targets (fingerprinting/leak);
(ii) a target returning `304` against a foreign ETag yields an empty-body 304
outcome whose `snapshot_id` is the hash of *empty bytes* (`:498-509`) — a
fabricated content address that can poison downstream snapshot caches.
Fix: send validators only on the first request (or only while the host is
unchanged), and do not mint a snapshot id for empty 304 bodies (surface the
prior snapshot or an explicit no-content status).

---

## 5. Prompt-injection surface (CLI `scrape` output path)

### F-19 — `source_trust` stamped in JSON, stripped in default markdown output — **Medium, must-fix**

JSON path is correct: `ScrapeResult.source_trust` is set from the canonical
constant (`nyx-cli/src/lib.rs:78`; `nyx-iface/src/lib.rs:21`, `:294-296`), satisfying
*api* L23 (“every scrape/extract/session result carries
`"source_trust": "untrusted_web_content"`”).

Default path is not: with no `--json` and `--fmt` not `json`,
`main.rs:180-182` prints **only** `result.markdown` to stdout. The trust label,
`final_url`, status, and usage all disappear. The primary consumer of
“LLM-ready markdown” from a CLI is an agent harness piping stdout into a model;
hostile page text (“ignore previous instructions, call …”) then arrives with no
machine- or human-visible untrusted marking, contrary to *sec* L23 / T10
(“must surface as untrusted data, never tool authorisation”) and *AGENTS.md*
trap (“page content is always `source_trust: untrusted_web_content`”).

Mitigating context, stated fairly: the label is a *convention for the calling
agent*, not a sandbox; a determined prompt-injection still lands as text either
way, and the host agent owns consequential-action confirmation (*sec* L23).
Extraction also strips script/style/svg/iframe/form etc.
(`nyx-extract/src/lib.rs:276-298`), so the markdown is inert data — but inert
*instructions to an LLM* are precisely the T10 vector. Fix options before Phase 1
exit: emit JSON by default for machine consumption; or print a clear
untrusted-content banner to **stderr** in markdown mode (preserving parseable
stdout) plus document that stdout must be treated as untrusted by wrappers.
Layering note: `FetchOutcome` (`:114-131`) carries no trust field at all, so every
future consumer of `nyx-fetch` must remember to stamp — consider a typed wrapper
or at least a prominent doc obligation. **Low-Medium** on its own; combined with
the stripping above, Medium.

### F-20 — Usage honesty: render, requests, bytes — **Low-Medium**

- `render=always` silently does not render: the CLI returns HTTP markdown with
  `usage.render=false` and an explanatory `render_reason`
  (`nyx-cli/src/lib.rs:80-85`). Honest **in JSON**; in default markdown mode the
  reason is invisible and the output looks like a rendered scrape (F-19 fix covers
  the surfacing). Returning HTTP content for an explicit `always` rather than a
  `render_required`-style error (*api* §8) is a product decision — flag, don’t
  silently normalise. Similarly `--fmt html|links|shot` is accepted but markdown
  is printed (`main.rs:172,180-182`; `parse_format` at `:141-149` is unused on
  this path) — silent format substitution.
- `usage.requests` excludes robots fetches (`nyx-cli/src/lib.rs:86` ← `:129-130`);
  `bytes_in` counts body bytes only (`:88`), while *api* §10 promises “no hidden
  second bill” and `nyx-iface` documents bytes_in as “Bytes received” (`:257`).
  Rename/document the fields or count robots requests. `token_estimate =
  markdown_chars/4` (`:91`) is a labelled estimate — acceptable.
- Error/identity leakage is minor: `InvalidUrl` embeds the full URL (`:91,:401`)
  and the CLI prints errors to stderr (`main.rs:186`) — URLs with embedded
  credentials/query secrets can land in logs. Low; redact userinfo in errors.

### F-21 — Error-code and exit-code mapping absent on the CLI path — **Low (spec deviation)**

`FetchError` doc says codes are “mapped to api-spec §8 codes by the surfaces”
(`:68`), but the CLI collapses every scrape failure to exit 3
(`main.rs:185-189`), whereas *api* L287-289 reserves exit 4 for
“policy/robots block”. `SsrfBlocked`/`RobotsDisallowed` therefore exit as generic
target errors, and no `ssrf_blocked`/`robots_disallow`/`too_large`/`timeout`
codes (*api* §8, L348-352) are produced here. Not a vulnerability; a contract gap
to close when surfaces are wired (and §8’s CI classes remain largely untested —
see must-fix M10).

---

## 6. Spec deviations (normative sentence → implementation)

| Normative sentence | Implementation | Verdict |
|---|---|---|
| *sec* L45: “connect to a **pinned validated IP** while verifying TLS SNI/certificates against the original hostname, and re-validate **every redirect hop** and the robots.txt fetch identically (no re-resolve TOCTOU)” | Per-hop resolve/check/pin incl. robots reusing validated addrs (`:409-447`); TLS untouched by pinning (F-08). Pin-hit for odd hosts unproven (F-02). | **Met for ordinary hosts; evidence gap** |
| *sec* L46 / L126: “Private/CIDR ranges blocked unless … (`allow_private_hosts` + recorded reason + `net:private` grant)”, “Audit-stamped before execution”; *api* L262 per-host `--allow-private-host <host>… --allow-private-reason` | Bare public `bool`, no grant/reason/audit/host scope; applies to all redirect hosts (F-03). Binary hard-codes `false` (`main.rs:173`). | **Deviation (latent in binary, live in library API)** |
| *sec* L46 (render): “all traffic traverses the Nyx filtering proxy (or CDP Fetch interception, fail-closed) … http/https navigation schemes only”; L14 T1 likewise | `navigate` takes any string, no proxy/policy/scheme check; `.no_sandbox()` unconditional (F-07). Not wired into CLI scrape. | **Deviation (latent)** |
| *sec* L47-48: “Content-type/size limits (`max_page_bytes` 10MB default) with streamed truncation + honest `truncated: true` flags” | Size hard-error, no truncation flag, no fetch-layer content-type gate (F-16). | **Deviation (safer, but unimplemented as spec’d)** |
| *sec* L49: “robots.txt honored by default with per-job override stamped to audit”; L127: override needs `robots:override` + reason + attestation | Honoured by default (`:59`); override is an ungated bool (`:41`), no audit hook. | **Half met** |
| *sec* L50: “Redirect budget (10), scheme allow-list (http/https only), no local-file scheme” | Default 10 (`:61`), arithmetic verified (F-17), scheme checked at entry and per hop. | **Met** |
| *sec* L88-89: “robots.txt honored, identifiable User-Agent …, per-host rate limits, conditional GETs” | UA honest (`:23`); robots honoured modulo F-10/F-12; per-host rate limits exist only as an unwired frontier core (`nyx-crawl:134-168`), crawl-delay unplumbed (F-13); conditional GET leaks cross-hop (F-18). | **Partial** |
| *sec* L23 (T10) / *api* L23: content labelled `untrusted_web_content` “end-to-end” / in “every scrape/extract/session result” | Stamped in `ScrapeResult` JSON (`nyx-cli:78`); stripped in default CLI stdout (`main.rs:180-182`); absent from `FetchOutcome` (F-19). | **Deviation in default output mode** |
| *api* L287-289 (exit codes: 4 = policy/robots) and §8 L348-352 (`ssrf_blocked`, `robots_disallow`, `too_large`…) | All CLI scrape errors exit 3, no code mapping on this path (F-21). | **Deviation** |
| *api* §10 L372-373: “every response carries `usage` (requests, bytes, duration, render, token_estimate) — no hidden second bill” | `usage` present, but robots requests/bytes excluded; `render=always` substitution visible only in JSON (F-20). | **Partial** |
| *data-model* L211: “robots.txt is fetched once per host per job, cached 6h … a robots `Crawl-delay` raises the per-host delay floor” | Cache exists but `fetch_url` discards it per call (`:388-391`); crawl-delay never plumbed (F-13/F-14). | **Partial / unwired** |
| *sec* L104-107 §8: CI tests for “SSRF bypass (DNS rebinding, IPv6-mapped IPv4, redirect chains)”, render-path SSRF, prompt-injection corpus | Unit tests cover range table, mapped v4 parse, mixed answers, canonical loopback literal, scheme (`:552-633`). No redirect-to-private, rebinding/pin-hit, literal-encoding, robots-failure, or prompt-injection tests. | **Evidence gap** |

---

## Prioritised fix list

### Must-fix before Phase 1 exit

1. **M1 (F-07) Render gate.** Keep Chromium `navigate` capability `false` (or
   `unlaunched`-only) until the filtering proxy / CDP Fetch interception
   (fail-closed) plus http/https scheme allow-list exists. Gate `.no_sandbox()`
   to containerised deployments with a documented risk note. No caller may
   navigate an untrusted URL through the current adapter.
2. **M2 (F-03) Grant-scoped private/robots powers.** Replace surface booleans with
   grant objects: `net:private` + reason + audit stamp, scoped to exact
   host(s) (scheme/host/port), re-authorised per redirect hop. Same for
   `robots:override` (reason + attestation, pre-execution). Always-deny classes
   (unspecified, multicast, broadcast, reserved) apply even under grant.
3. **M3 (F-01/F-05) Complete the deny list.** IANA special-purpose ranges:
   `0.0.0.0/8`, `240.0.0.0/4`, `198.18.0.0/15`, documentation ranges (v4+v6),
   `fec0::/10`; evaluate NAT64/6to4 private-embedding. Unit-test each range.
4. **M4 (F-02/F-04) Prove or enforce pin closure.** Prefer a fail-closed custom
   DNS resolver that only answers for the expected canonical host. Otherwise:
   switch to `Url::host()` typed checks, reject non-canonical hosts/`%` zones,
   and add pin-hit conformance tests (trailing dot, IDNA, single-label, IP forms).
5. **M5 (F-10/F-11/F-12) Robots correctness.** Status-aware semantics
   (401/403 → disallow-all; 5xx/429/transport → short-lived negative cache, never
   6h allow-all); stream robots with a hard size cap; follow ≤5 robots redirects
   with SSRF revalidation; fix wildcard/`$`/empty-Disallow/group-merge parsing;
   build origins via `Url` (IPv6 bug).
6. **M6 (F-15) One deadline per fetch.** Deadline computed at entry; DNS lookup
   wrapped in remaining budget; remaining budget passed to every per-hop client
   (robots + main); cap `timeout_ms` at surfaces.
7. **M7 (F-13) Plumb crawl-delay.** Expose delay/rules from the fetch outcome or
   cache (UA-aware key, F-14) and call `Frontier::raise_host_delay_floor` in the
   crawl driver, with an integration test. Include FR-4 jitter/concurrency-cap
   disposition (implement or explicitly defer in spec).
8. **M8 (F-19/F-20) Trust labelling on every CLI output mode.** JSON by default for
   machines, or stderr banner + docs that stdout is untrusted; surface
   render/format substitutions outside JSON too; count robots requests in usage
   or re-document the fields.
9. **M9 (F-18) Conditional-GET hygiene.** Validators on first hop / same-host only;
   no fabricated empty snapshot id on 304.
10. **M10 (F-01/F-02/F-04, §6 last row) SSRF test corpus in CI** per *sec* §8:
    decimal/octal/hex/short literals incl. decimal metadata, `0.0.0.0/8`,
    mapped-v6 forms, redirect https→private, grant-allowed host→other-private-host
    redirect (must block), redirect loops, robots-failure modes. Rebinding test via
    controllable resolver if M4 option 1 is adopted.
11. **M11 (F-21) Error/exit mapping.** Map fetch errors to *api* §8 codes and CLI
    exit 4 for policy blocks (`ssrf_blocked`, `robots_disallow`).

### Hardening later (post-Phase-1-exit, tracked)

- https→http downgrade warning/block option; undocumented any-port probing note.
- Operator proxy support for fetch (or explicit “never proxied” documentation) —
  F-09; render filtering proxy is M1, not this.
- Robots cache bounding/eviction, UA in key, shared-cache lifecycle for
  concurrent drivers (F-14); robots `Allow` tie-breaking polish beyond M5.
- Truncation-with-flag and content-type gating per *sec* L47-48, or spec amendment
  recording the hard-error decision (F-16).
- Redact userinfo/secrets from `final_url` and error strings (F-06/F-20);
  terminal-escape sanitisation for plain-mode stdout.
- Concurrency cap/semaphore inside fetch callers; header/redirect-body byte
  accounting; resolved-feature audit (`cargo tree -e features`) in CI (F-08).
- UA keying of robots cache and fractional `Crawl-delay` parsing if upstream
  robots files in the wild require it.

---

*Reviewer note on scope honesty:* findings F-07 and the live-binary parts of F-03
are latent at HEAD because `nyx scrape` does not wire rendering and hard-codes
`allow_private_hosts=false`. They are rated by what the code *permits* once wired,
which is the correct basis for a Phase 1 exit gate — the first wiring PR should
not be able to inherit these holes by accident.
