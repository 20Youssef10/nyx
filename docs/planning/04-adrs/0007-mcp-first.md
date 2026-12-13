# ADR-0007: MCP as a co-equal, first-class surface — not a wrapper

- **Status:** Accepted (13 Dec 2026, Phase 0 gate — S2 green on CI, run 49159276378)
- **Date:** 2026-12
- **Deciders:** Nyx project owner + planning suite

## Context

Every incumbent now ships MCP (Firecrawl, Crawl4AI Cloud, Apify, Browserbase/Stagehand
hosted server) — the research confirms "agent-ready" became the battleground in
2025–2026. But the *shape* is consistently the same: REST is the real API, and MCP is a
translation layer wrapping it — inheriting REST's human-centric concepts (API keys tied
to accounts, page-based pagination, sync-only responses, error strings) rather than
agent-centric ones (tool-shaped operations, progress notifications, budgets, typed
errors as data, identity per agent).

The market timing (MCP adoption curve; Firecrawl even prices "for AI agents") rewards
whoever designs *for* tool-calling agents at the core. Nyx's wedge (product vision §5.1)
is exactly this; ADR-0003 already makes local stdio MCP a first-class binary mode.

## Decision

**MCP is a mechanically co-equal projection of the same `nyx-iface` operation
definitions as REST, CLI and the SDKs — not a wrapper.** The projection mechanism
is deliberately hybrid (`architecture.md` §6, validated by Spike S2): one
utoipa-rendered OpenAPI source in `nyx-server` with schemars-equivalence contract
tests; hand-written axum/rmcp/clap adapters whose schemas/flags are snapshot- and
contract-tested against `nyx-iface`; SDK typed models generated from the committed
OpenAPI by the S2-pinned generator plus hand-written SSE/binary layers; Studio
hand-built for the six core operations in v1. Engine operations are invocable
identically from every surface (a job submitted via MCP is inspectable from Studio,
controllable from CLI, scriptable from SDKs); operator-only CLI commands have no
MCP twin by design. Target transport is **MCP 2026-07-28** (stateless:
`server/discover` negotiation + per-request `_meta`; no `initialize` handshake,
session header or resumable-SSE/`Last-Event-ID` assumption — jobs persist
server-side and clients re-attach by `job_id`) with 2025-11-25 compatibility.

1. One operation set (api-spec §2) with typed inputs/outputs, projected as above.
2. **Agent-native MCP design rules** (api-spec §4.2): one operation per tool, minimal
   required fields, defaults everywhere; progress notifications on streamable HTTP for
   long jobs; structured error objects (code, message, hint, retryable) as tool results,
   never string errors; `budget_remaining` surfaced on responses so agents self-throttle;
   optional ops (`answer`, `search`) advertised with their configuration requirements
   rather than hidden.
3. **Principals apply uniformly**: MCP over HTTP uses the same API-key principal model
   as REST; stdio MCP runs as an **owner-provisioned agent principal** (`nyx mcp --agent <name>`; scopes/budgets in local config) — never the owner by default; `--as-owner` is interactive-TTY only. An agent
   gets an identity and a leash, not a shared human key.
4. Local stdio default (zero network, zero ports — but still an agent principal, rule 3) for agent CLIs; streamable-HTTP hosted by `nyx serve` (`/mcp`) for
   self-hosted servers. Implemented with the official **rmcp** SDK (pinned 3.x — a fast-moving line shipping weekly minors in late 2026; upgrades are deliberate and contract-tested). Versions are negotiated by discovery; agents
   feature-detect by discovery + `_meta`, not by listing tools alone.
5. MCP tool *ergonomics* are benchmarked (agent-loop test suite: tokens per task,
   tool-call success rates) — part of NyxBench, not vibes.

## Consequences

**Positive:**

- The wedge is mechanical, not aspirational: "built for agents" is verifiable in the
  schema design (small tools, streaming progress, budgets) — and differs visibly from
  incumbent wrapper servers.
- Local stdio MCP = agent web access inside the agent's own sandbox with no external
  network dependency — a deployment posture none of the incumbents offer without either
  their cloud or user-run servers with keys.
- One interface layer means no drift between surfaces — the historical failure mode of
  wrapper MCP servers (lagging behind REST features) cannot occur by construction.
- Principals + budgets on MCP directly enable the "agents grow up on Nyx" fleet story:
  50 agents, 50 identities, each capped, all auditable.

**Negative / costs:**

- Tool-schema generation discipline: every op change must consider MCP shape (breaking
  tool schema = breaking agents) — versioned like the REST contract (api-spec §9). rmcp 3.x minors land weekly — pin exactly and upgrade deliberately behind contract tests.
- MCP spec evolution (transports, capabilities) requires a maintained server
  implementation; contained within `nyx-mcp` crate behind stable `nyx-iface` types.
- Progress notifications and streams add server complexity vs request/response-only —
  bounded by the durable `job_events` log (`data-model.md` §6) with
  re-attach by `job_id`; no MCP SSE resumability is assumed.

## Alternatives considered

| Alternative | Why rejected |
|---|---|
| REST-first + MCP wrapper (incumbent pattern) | Drift, wrapper lag, human-centric concepts leak to agents; forfeits the wedge |
| MCP-only (no REST) | Data teams/platform consumers need HTTP APIs, webhooks, OpenAPI; REST remains the lingua franca of pipelines and observability stacks |
| GraphQL surface for advanced queries | No demand from either persona; operational cost; SSE covers streaming needs |
| A2A/agent-protocols beyond MCP | Watch-list only; MCP is where the ecosystem standard landed; interface layer keeps future projections cheap |

## References

- `../01-research/market-and-trends.md` §2.1 (MCP became the standard)
- `../03-specs/api-spec.md` §4 (MCP projection + design rules), §2 (op set)
- `../03-specs/architecture.md` §6 (projection mechanism)
- `../03-specs/data-model.md` §2.1 (principals/budgets)
- ADR-0003 (stdio mode), ADR-0001 (single source of definitions)
