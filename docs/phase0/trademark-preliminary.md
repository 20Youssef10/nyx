# Phase 0 preliminary trademark / name-availability check — “Nyx”

- **Date:** 13 December 2026
- **Status:** Preliminary, evidence-dated snapshot. Not a clearance opinion.
- **Context:** [ADR-0002](../../research-docs/04-adrs/0002-license-apache-2.md) §Decision 4
  (license choice unaffected; trademark search is a Phase 0 exit criterion; owner fallback
  decision of 13 Dec 2026) and
  [brainstorm.md](../../research-docs/02-vision/brainstorm.md) §13 (“Nyx” used in unrelated
  security products; trademark search is a Phase 0 exit criterion) and §16 item 5.
- **Scope of this check:** dated HTTP probes of the publication names, plus a web-source
  scan for known “NYX”/“Nyx” uses relevant to software (Nice Classes 9 and 42 in
  particular). No accounts, repositories, packages, or images were created; no
  publication was attempted; no builds were run.

> **This report is NOT legal advice and is NOT a substitute for a professional
> trademark clearance search** (USPTO, EUIPO / WIPO Global Brand Database, the
> relevant national registers such as the UK IPO, and company registers) **before
> any public launch.** Registry-availability probes say nothing about registrability
> or infringement, and the mark leads below include secondary-source summaries that
> have not been verified against the official registers in this pass.

## 1. Name-availability probes (13 December 2026)

Method: `webfetch` against the registry APIs (shell `curl` to some hosts times out
in this environment), plus the authenticated `gh` CLI (active account
`20Youssef10`; `shinzero-code-test` also logged in) for GitHub. A “200” below means
the registry returned a record for that exact name; a “404” means it did not.

| # | Probe | Result (HTTP) | Evidence |
|---|---|---|---|
| 1 | PyPI `nyx` — `https://pypi.org/pypi/nyx/json` | **200 — taken** | Package `nyx`, owner `atagar`, latest `2.1.0` (12 Jan 2019): “Terminal status monitor for Tor”, GPLv3, homepage `nyx.torproject.org`. `pip install nyx` installs the Tor monitor. |
| 2 | npm `nyx` — `https://registry.npmjs.org/nyx` | **200 — taken** | Package `nyx`, maintainer `giodamelio`, latest `0.1.0` (15 Jul 2014): “A blogging platform…”, keywords blog/static/cms. |
| 3 | npm `@nyx/sdk` — `https://registry.npmjs.org/%40nyx%2Fsdk` | **404 — exact package not published** | The error body is `404 GET …/%40nyx%2Fsdk`. See the scope caveat below: 404 for one package name does not make the `@nyx` scope claimable by this project. |
| 4 | Docker Hub official image `library/nyx` — `https://hub.docker.com/v2/repositories/library/nyx/` | **404 — no such official image** | `library/*` is Docker’s curated official-images namespace; it is not claimable by public projects in any case. A project image would live under its own user/organisation namespace (or GHCR). |
| 5 | Docker Hub bare namespace `nyx` — `https://hub.docker.com/v2/users/nyx/` and `…/v2/organizations/nyx/` | **404 / 404 — no `nyx` user or organisation found** | `https://hub.docker.com/v2/repositories/nyx/` returned HTTP 200 with `count: 0`. So unlike npm/GitHub (below), no Docker account named `nyx` was found on 13 Dec 2026. Registration was **not** attempted and Docker may reserve or reject names at sign-up, so claimability is “no existing holder found”, not “guaranteed available”. Note many third-party images already exist as `<owner>/nyx` (Docker search, 13 Dec 2026: e.g. `mooltiverse/nyx`, `mozillasecurity/nyx`, `nyxslame/nyx`). |
| 6 | GitHub `20Youssef10/nyx` | **404 — no repository** | Unauthenticated `GET https://api.github.com/repos/20Youssef10/nyx` → 404; authenticated `gh repo view 20Youssef10/nyx` → “Could not resolve to a Repository”. The name is free under this owner account at probe time. |
| 7 | GitHub `shinzero-code-test/nyx` | **404 — no repository** | Same two probes, same result. The name is free under this owner account at probe time. |
| 8 | GitHub bare login `nyx` (context) | **User exists** | `gh api users/nyx` → 200, `login: nyx`, `type: User`, 11 public repos; `gh api orgs/nyx` → 404. So `github.com/nyx/nyx` cannot be used — the bare login is held by an unrelated user. Publication would have to sit under an owner account/organisation the project controls (rows 6–7 show those paths are currently free). |
| 9 | crates.io `nyx` (bonus probe; the engine is Rust) — `https://crates.io/api/v1/crates/nyx` | **200 — taken** | Crate `nyx`, owner `evenorog`, latest `2.2.3` (21 Mar 2025): “A no-std implementation of the TOTP algorithm”, 28,571 downloads. |

### The `@nyx` npm scope caveat (important)

Row 3 alone is misleading. The npm search index query
`https://registry.npmjs.org/-/v1/search?text=scope%3Anyx` returned
`{"objects":[],"total":0}` at `2026-12-13T18:56:56Z` — no package is currently
published under `@nyx`. **But** an npm account named `nyx` exists: it is a
maintainer of the legacy `bb8` package (`https://registry.npmjs.org/bb8` lists
maintainer `nyx`), and `https://www.npmjs.com/~nyx` renders that user’s profile.
An npm scope is controlled by the user/organisation of the same name, so on this
evidence the `@nyx` scope belongs to that unrelated account holder, not to this
project. Publishing `@nyx/sdk` would therefore require controlling that account
(which the project does not) or renegotiating the name. The safe reading is:
**`@nyx/sdk` is unpublished, but the `@nyx` scope is not shown to be available
to this project.** This was not tested by attempting a publish, deliberately.

### Probe summary

- `nyx` as a bare distribution name is **unavailable on PyPI, npm, and crates.io**
  (all HTTP 200 with unrelated owners).
- The `library/nyx` Docker path does not exist and is not claimable; a bare
  Docker `nyx` user/org was not found (404/404), but that namespace is
  unverified and unclaimed.
- `<owner>/nyx` GitHub repositories are free under both owner accounts checked,
  while the bare `github.com/nyx` login is taken by an unrelated user.

## 2. Known conflicting or confusing “NYX” / “Nyx” uses

These findings come from web sources consulted on 13 December 2026
(Exa search — rate-limited after the first batch — Tavily search, primary
registry/repository pages, and publisher/owner pages). They are leads for a
professional search, not verified register entries, except where a primary
source is cited. They are grouped by relevance to a developer software product
in Classes 9/42 (downloadable software / SaaS and software services).

### 2.1 Exact-match software uses — closest conflicts

- **PyPI `nyx` (Tor monitor).** Exact name, Python CLI for system administrators
  (probe row 1). Direct distribution-name collision for the planned Python SDK,
  and security-adjacent (Tor). This is the collision already noted in the
  monorepo `AGENTS.md` publication-name warning.
- **Production security scanners called Nyx (commercial, web-found).**
  `nyxsec.dev` presents “Nyx Scanner” (deterministic source-to-sink scanning)
  and “Nyx Agent” as local security tools; `getnyx.io` presents “Nyx: a
  local-first security scanner” installed via `cargo binstall nyx-scanner`
  with a `nyx scan .` CLI. A single-binary local developer security CLI is
  about as close in channel and form factor to this project’s planned CLI as a
  conflict can get, even though the function (code scanning vs web crawling)
  differs.
- **Nyx Suite / NyxGate (MCP security gateway).** `nyxai.io` presents a “Nyx
  Suite” (NyxEndpoint, NyxBrowser, NyxGate, NyxCloak, NyxCommand) for AI-agent
  data protection; NyxGate is specifically “the security gateway between AI
  agents and their MCP tools”. This planned project is also MCP-first
  agent tooling (ADR-0007 in the planning suite), so the overlap is not merely
  “software” in the abstract but agent/MCP developer tooling.
- **Other security consultancies/products using NYX/Nyx.** `nyxadsec.com`
  (“NYX AdSec — Cybersecurity, Automation & Custom Software”, NYX Advanced
  Security S.A.) and `nyxsecuritysolutions.com` (“Nyx Software Security
  Solutions”, embedded/OS security) were returned by search on 13 Dec 2026.
  Treat these as leads to verify professionally; they reinforce brainstorm.md
  §13’s note that “Nyx” is used in unrelated security products.
- **Registered-mark lead — NYX, NYM Technologies SA (USPTO).** A secondary
  aggregator summary (TrademarkElite) reports a **REGISTERED** USPTO standard-
  character mark **NYX**, Serial `79347056`, Registration `7341561`
  (registered 2 Apr 2024), covering Class 9 (downloadable software including
  e-commerce, secure remote access and token software), Class 36 (financial
  services) and Class 42 (SaaS/PaaS and computer security services). If this
  summary is accurate, it is an exact-match live registration spanning the
  very classes (9/42) this project would occupy — the single most important
  item for a professional searcher to confirm or refute against the USPTO
  register itself. **It was not verified against the USPTO in this pass.**
- **Composite-mark lead — CLEAFY NYX (EUIPO).** A TMDB summary reports an
  EUIPO word mark **CLEAFY NYX** (file `019348106`, filed 15.04.2026,
  registered 22.08.2026) in Classes 9/42 for cyber-fraud/cybersecurity
  detection software and SaaS. This is a composite mark, not bare NYX, but
  the NYX element sits in the exact field; again, a lead for EUIPO
  verification, sourced secondarily here.
- **Crowded developer namespace “nyx”.** Beyond the registries in §1, GitHub
  search on 13 Dec 2026 returned numerous unrelated exact-name software
  projects, including `evilsocket/nyx` (forensic-trace cleaning script,
  991 stars), `thecynetx/nyx` (anti-censorship proxy suite), `nyx-space/nyx`
  (Rust astrodynamics toolkit with Python bindings, 514 stars),
  `AMReX-Astro/Nyx` (cosmological simulation code) and `chaotic-cx/nyx`
  (NixOS flake collection). None of these is asserted to hold a registered
  mark, but collectively they make bare-`nyx` discovery, search results and
  word-of-mouth attribution unreliable for a new developer tool.

### 2.2 Different-field uses — famous, but not software on this evidence

- **NYX Professional Makeup / NYX Cosmetics (L’Oréal).** Founded 1999 in Los
  Angeles; acquired by L’Oréal in 2014 (L’Oréal Finance press release,
  18 Jun 2014). US registration `5105184` for **NYX PROFESSIONAL MAKEUP**
  (L’Oréal USA Creative, Inc., registered 20 Dec 2016) covers cosmetics and
  makeup brushes in Classes 3/21, and L’Oréal holds further NYX registrations
  in classes such as 18/21/35. This is a large, actively enforced beauty
  brand (e.g. WIPO UDRP D2019-2655 transferred `nyx-cosmetics.com` to
  L’Oréal). On the evidence found it is a **different-field** use (cosmetics,
  not software), so it is principally a search-visibility and
  brand-confusion problem rather than a Class 9/42 conflict — but only a
  professional search can assess dilution/famous-mark risk.
- **NYSE / “NYX” exchange ticker and marks (historical).** NYSE Group shares
  began trading under symbol **NYX** on 8 Mar 2006, and NYSE Euronext traded
  as NYSE: NYX from the 4 Apr 2007 merger until its acquisition by
  Intercontinental Exchange (deal approved Dec 2012; NYSE Euronext defunct
  2013). NYSE Euronext’s 2012 Form 10-K lists “NYX®” among its trademarks.
  The ticker use is historical and financial-services in field, not a
  current software product on this evidence; successor owners (ICE/Euronext)
  may nonetheless retain relevant marks, which a professional search should
  check.

## 3. Recommendation

Applying ADR-0002’s fallback verbatim — *“if the search finds a conflicting
mark, or the `nyx` PyPI/npm/Docker names are unavailable, the project renames
before first public publication”* — the probe evidence already satisfies the
second limb for publication names:

1. **Bare `nyx` is unavailable for publication.** PyPI `nyx` (200, Tor
   monitor), npm `nyx` (200, blogging platform) and crates.io `nyx` (200,
   TOTP library) are all held by unrelated owners; the npm `@nyx` scope
   appears to belong to an unrelated account holder (§1 caveat); and
   `library/nyx` is a curated namespace that does not exist (404) and could
   not be claimed regardless. Independent of trademark law, these names
   cannot be published to.
2. **Proceed privately as `nyx`; do not publish publicly under that name.**
   A private repository named `nyx` (both owner paths currently free, §1
   rows 6–7) is fine for Phase 0 planning and development, consistent with
   the monorepo `AGENTS.md` warning. No public repo, package, or image
   should be created under the bare name.
3. **Rename triggers for first public publication are met now.** Before any
   public release, the owner should either (a) adopt a new publication name,
   or (b) adopt distinct distribution names under namespaces the project
   controls (for example a project-owned npm scope and a project-owned
   Docker/GHCR namespace) — in either case with the new candidate(s) put
   through this same probe battery. No candidate name is asserted to be
   available in this report; none was probed.
4. **Commission the professional clearance search before public launch.**
   It must at minimum verify against the official registers: the reported
   NYM Technologies NYX registration (USPTO Reg. `7341561`, Classes 9/36/42),
   the reported CLEAFY NYX EUIPO mark (Classes 9/42), any live NYX rights of
   L’Oréal and of ICE/Euronext successors, and common-law uses by the
   security products in §2.1 (Nyx Scanner/Agent, NyxGate, NYX AdSec) —
   searching Classes 9 and 42 (and, if the NYM lead verifies, also 36/38)
   in the US, EU/UK and the owner’s home jurisdiction, plus company-register
   and domain checks.
5. **Re-probe on rename and record the outcome.** Once a candidate name is
   chosen, re-run every probe in §1 (same endpoints, dated) for it, then
   record the decision by amending/superseding ADR-0002’s naming note
   through the normal Phase 0 gate. This report makes no edit to specs or
   ADRs.

**Bottom line:** keep building privately as `nyx` if useful, but plan on the
basis that the public product will need a different distribution name, and
treat the NYM Technologies Class 9/42 lead and the NyxGate/Nyx Scanner
security products as the priority items for professional clearance.
