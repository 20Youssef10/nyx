# Product

## Register

product

## Users

Nyx Studio serves two personas on the same screens, with no mode switch
between them.

- **Non-developer, no-code operator** (the default experience). First
  hour: fill in a form, get a scheduled crawl running, download results
  as CSV — zero terminal. They think in plain words ("run this every
  day", "show me what changed"), not JSON specs.
- **Developer / operator power user**. JSON specs, job events and
  payloads are their working surface. Advanced detail must be one
  click away in place, never hidden behind a separate "pro mode" and
  never removed for the sake of simplicity.

Theme-switchable (dark/light) operation is a product feature: Studio
is used for long monitoring sessions in dark rooms and for daytime
desk work, so both themes are first-class, persisted per browser.

Job-to-be-done per screen:

- **Jobs** — run and inspect crawls: what is running, what finished,
  what failed, and stop a run that should not continue.
- **Datasets** — browse collected results and export them (CSV/JSONL/
  parquet) for use elsewhere.
- **Schedules** — automate recurring crawls without a terminal.
- **Monitors** — notice changes on watched pages and see how far each
  page moved since the last snapshot.

## Product Purpose

Nyx Studio is the bundled web dashboard served by `nyx serve` under
`/ui`. It turns the Nyx crawl/extract engine into a calm night-workshop
instrument: scheduled crawls are created from a form, their results
accumulate in datasets, and monitors report drift. Success is a
non-developer getting from form to scheduled crawl to CSV in the first
hour, while a developer can still inspect every spec, event and
payload without leaving the page.

## Brand Personality

Nocturnal precision: a calm, exact, trustworthy night-workshop
instrument — "The night crawler." Three words: **nocturnal / precise /
calm**. Low-glare surfaces for long sessions, honest labels for where
data came from (pages are always untrusted web content), and no
decorative theatrics. The interface should feel like a well-kept
workbench at 2 a.m., not a sales console.

## Anti-references

- Generic SaaS admin template: pale grey-blue chrome, blue buttons
  everywhere, uniform card grids.
- Purple gradients, gradient text, glassmorphism.
- Oversized rounded cards and ghost cards (border plus wide soft
  shadow).
- Cream/sand "AI default" backgrounds.
- Upsell/upgrade chrome of any kind. Nyx has no monetisation, no
  accounts and no tiers; Studio must never look like a SaaS console
  selling plans.
- Decorative brand theatrics: hero metrics, eyebrow kickers, numbered
  section markers, entrance choreography. This is a tool; Linear /
  Raycast-grade clarity is the bar — keyboard-friendly density and
  honest empty states that teach the next action.

## Design Principles

1. **Night-work calm** — low-glare, tinted-neutral surfaces that stay
   comfortable through long monitoring sessions; one accent used
   sparingly for action and selection only.
2. **Progressive disclosure** — the simple plain-language path first,
   power detail (JSON specs, events, payloads) one click away in an
   "Advanced" disclosure on the same screen. Nothing advanced is
   hidden behind a mode switch; nothing simple is blocked by jargon.
3. **Honest states** — loading, empty and error states teach the next
   action instead of saying "nothing here". Provenance stays visible:
   data collected from pages is labelled as page content, and status
   is always text plus colour, never colour alone.
4. **Density with legibility** — tables and data first, decoration
   last. Full-width tables, tabular numerals for counts, hairline
   rules instead of zebra striping or boxed cards around every row.

## Accessibility & Inclusion

WCAG 2.2 AA is the floor. Body text contrast ≥ 4.5:1 in both themes
(all token pairs are documented with measured ratios in DESIGN.md);
focus is visible on the accent colour; every control is keyboard
operable and carries a real label; status is never carried by colour
alone (a text label sits beside every status dot); motion honours
`prefers-reduced-motion` by collapsing to instant state changes.
