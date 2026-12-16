# Nyx Studio design system

Visual system for Nyx Studio (`ui/`), the bundled dashboard served by
`nyx serve` under `/ui`. Strategic context (users, personality,
principles) lives in `PRODUCT.md`; this document is the visual
contract: tokens, typography, layout, components, motion, theming.

Colour strategy: **Restrained** (product default). Tinted neutrals
around one accent hue, used on ≤10% of any surface for primary
actions, current selection and focus only. The accent hue (230°) is
anchored on the impeccable palette seed `seed-164`,
`oklch(0.550 0.105 230)` ("deep harbour at dawn" — composed here for
a night-workshop mood: cold steel-blue light on near-black water).

```yaml
brand:
  name: Nyx Studio
  personality: nocturnal / precise / calm
  seed: oklch(0.550 0.105 230)
  strategy: Restrained
colors:
  dark:
    bg: oklch(0.145 0.011 230)
    surface: oklch(0.195 0.012 230)
    surface-alt: oklch(0.165 0.013 230)
    ink: oklch(0.920 0.008 230)
    muted: oklch(0.660 0.012 230)
    accent: oklch(0.700 0.110 230)
    accent-solid: oklch(0.500 0.125 230)
    on-accent: oklch(0.990 0.002 230)
    border: oklch(0.320 0.014 230)
    code-bg: oklch(0.120 0.012 230)
    success: oklch(0.740 0.120 155)
    warning: oklch(0.800 0.120 80)
    danger: oklch(0.720 0.150 25)
  light:
    bg: oklch(1.000 0.000 0)
    surface: oklch(0.970 0.006 230)
    surface-alt: oklch(0.955 0.009 230)
    ink: oklch(0.220 0.015 230)
    muted: oklch(0.460 0.012 230)
    accent: oklch(0.480 0.130 230)
    accent-solid: oklch(0.500 0.135 230)
    on-accent: oklch(0.990 0.002 230)
    border: oklch(0.820 0.010 230)
    code-bg: oklch(0.955 0.009 230)
    success: oklch(0.420 0.130 155)
    warning: oklch(0.440 0.120 75)
    danger: oklch(0.480 0.180 25)
typography:
  sans: system-ui, -apple-system, "Segoe UI", Roboto, sans-serif
  mono: ui-monospace, "SF Mono", SFMono-Regular, Menlo, Consolas, monospace
  scale_rem: [0.75, 0.875, 1, 1.125, 1.25]
spacing:
  base: 4px
  scale: [4, 8, 12, 16, 20, 24, 32]
rounded:
  panel: 12px
  control: 6px
  pill: 999px
```

## Brand assets

The Nyx mark (selected December 2026, exploration round v3) is a
bold moon-silver **N** monogram on a deep ink-navy square tile: the
N diagonal sweeps into a crescent moon with a small steel-blue
four-point star in the negative space. Full rules, sampled colours
and the pre-adoption exploration record live in
[`brand/README.md`](brand/README.md); the summary contract is:

- **Master:** `brand/nyx-logo.png` (1254 × 1254). Always derive new
  sizes from the master; never redraw or recolour the mark (no
  rotation, stretching, effects, or stripping the navy tile — on
  light backgrounds the tile is shown as-is).
- **Derivatives:** `brand/favicon-32.png` (32 × 32),
  `brand/favicon-16.png` (16 × 16) and
  `brand/apple-touch-icon.png` (180 × 180), Lanczos-downscaled from
  the master. Minimum size for the master as a logo is 24px
  digital; clear space on all sides is at least the height of the
  star.
- **Studio:** the sidebar wordmark shows the mark at 28px with 6px
  radius beside the word “Nyx” and the “The night crawler” sub-line
  (the document title remains “Nyx Studio”). Icon copies in
  `ui/public/` (`favicon.png` = the 32 × 32 derivative,
  `favicon-16.png`, `apple-touch-icon.png`) are copied by Vite to
  the `dist/` root, so `nyx serve` serves them under `/ui/` with an
  `image/png` content type; `ui/index.html` references them
  relatively. The sidebar image itself is imported from
  `ui/src/assets/nyx-logo.png` (56 × 56, 2× the display size).
- **Exploration record:** the v1–v8 variants considered before
  adoption are not retained in the repository (see
  `brand/README.md` for the per-round dismissal rationale); only
  the adopted master and its derivatives are committed.

## Colours

All colours are OKLCH custom properties, selected by
`[data-theme="dark"]` / `[data-theme="light"]` on `<html>` (see
Theming). Neutrals carry a whisper of the brand hue (chroma
0.006–0.015 at hue 230°) instead of warm or cool tinting by reflex;
the light background is pure white and the dark background is a
near-black tinted only toward the accent hue.

- `--bg` — app background. Dark is the default theme (night work);
  light is pure white.
- `--surface` — content surface: panels, tables, inputs.
- `--surface-alt` — second neutral layer for sidebar, topbar and
  code blocks, so chrome reads as one darker/lighter band against
  content.
- `--ink` — body text. ≥7:1 against every surface in both themes.
- `--muted` — secondary text (hints, table headers, timestamps).
  Measured ≥5.89:1 on every surface it sits on (see Contrast).
- `--accent` — text-safe accent: links, focus rings, selected-row
  tint source, current-nav indicator. Not a fill.
- `--accent-solid` + `--on-accent` — filled primary buttons only.
  Near-white text on the solid fill measures 5.49:1 (dark) /
  5.42:1 (light).
- `--border` — 1px hairlines for panels, table rules, controls.
  Borders are structure, not decoration: no wide soft shadows paired
  with them.
- `--success`, `--warning`, `--danger` — semantic state colours for
  status dots, pill text and error banners. Each is always paired
  with a text label. Pill/banner backgrounds are a 12% `color-mix`
  tint of the semantic colour into `--surface`.

### Contrast (measured, WCAG 2.2 relative luminance)

Computed from the OKLCH tokens above (linearised sRGB). Floor for
body text is 4.5:1; every pair below clears it, most by a wide
margin. Muted text was deliberately kept darker/lighter than the
usual "elegant grey" failure zone.

| Pair | Dark | Light |
|---|---|---|
| ink on bg | 15.64:1 | 17.27:1 |
| ink on surface | 14.44:1 | 15.85:1 |
| ink on surface-alt | 15.21:1 | 15.18:1 |
| muted on bg | 6.38:1 | 7.10:1 |
| muted on surface | 5.89:1 | 6.52:1 |
| muted on surface-alt | 6.21:1 | 6.24:1 |
| accent (links/focus) on surface | 7.00:1 | 5.59:1 |
| on-accent on accent-solid | 5.49:1 | 5.42:1 |
| success text on surface / on its 12% pill tint | 8.32:1 / 6.78:1 | 7.10:1 / 5.88:1 |
| warning text on surface / on its 12% pill tint | 9.67:1 / 7.75:1 | 7.25:1 / 6.02:1 |
| danger text on surface / on its 12% pill tint | 6.90:1 / 5.84:1 | 6.60:1 / 5.37:1 |
| ink on code-bg | 16.04:1 | 15.18:1 |

## Typography

One system sans family carries headings, labels, body and data —
no webfont downloads (Studio is local-first and must work offline).
One mono stack for specs, events, payloads, IDs and counts. Fixed
rem scale, ratio ≈1.125–1.2, never fluid clamp headings in product
UI:

| Token | Size | Use |
|---|---|---|
| `--text-xs` | 0.75rem (12px) | hints, pill labels |
| `--text-sm` | 0.875rem (14px) | table headers, secondary text, buttons |
| `--text-base` | 1rem (16px) | body, inputs |
| `--text-lg` | 1.125rem (18px) | screen title, panel headings |
| `--text-xl` | 1.25rem (20px) | wordmark only |

Sentence case everywhere (no uppercase tracked labels, no eyebrow
kickers). Prose line length is capped at 65–75ch; data tables are
allowed to run full width. Numeric columns use `tabular-nums`.
Headings use `text-wrap: balance` where they can wrap.

## Layout

- App shell: fixed left sidebar (wordmark, nav, health status,
  theme toggle at the bottom) + workspace column with a topbar
  (screen title, OpenAPI link, API-token field). Below 900px the
  sidebar collapses to a top tab bar; nav scrolls horizontally and
  health/theme stay reachable.
- Main content has **no max-width**: tables run full-width for-data
  density. Standalone code/prose blocks cap at 75ch.
- Spacing on a 4px base (4/8/12/16/20/24/32). Panels pad at 16px;
  screens stack at 24px rhythm. No nested cards.
- Table wrappers scroll horizontally on narrow viewports instead of
  squeezing columns.

## Shapes & elevation

- Panels: 12px radius maximum, full 1px border, **no shadow** (and
  never border + wide soft shadow together — the ghost-card ban).
- Controls: 6px radius. Pills/badges: fully rounded.
- Z-index scale only: content 0, sticky table header 1, sidebar 2,
  topbar 2. No arbitrary 999s.

## Components

One consistent vocabulary across all four screens. Every
interactive component implements default, hover, focus-visible,
active, disabled, loading and error states.

- **Buttons** — `.btn` base (bordered, `--surface`); `.btn-primary`
  is the *only* filled accent button and appears once per view (the
  view's single primary action); `.btn-danger` is danger-coloured
  text/border for destructive actions (cancel job, delete schedule)
  and never filled; `.btn-quiet` for nav and cron presets.
- **Inputs/selects/textareas** — 1px border, `--surface` fill,
  `--muted` placeholder (≥4.5:1), accent focus ring; every field has
  a `<label htmlFor>`. Inline validation errors sit under the field
  with `role="alert"`.
- **Tables** — sticky header on `--surface-alt`, hairline row rules
  (no zebra), row hover tint, selected row = accent tint +
  `aria-selected`, numeric cells `tabular-nums`. Selectable rows are
  keyboard operable (Enter/Space) with a visible focus ring.
- **Status pills** — dot + text label (never colour alone):
  completed/success, failed/cancelled/danger, running/warning,
  queued/other neutral. Same treatment for the connection health
  indicator ("Connected" / "Offline" / "Checking…").
- **Panels** — full-border, ≤12px radius, no shadow pairing.
- **Badges** — counts only (e.g. item counts), neutral tint.
- **Code blocks** — mono, `--code-bg`, horizontal scroll inside the
  block, capped at 75ch in panels. JSON specs, job events and
  payloads live here, inside `<details>` "Advanced" disclosures
  (payloads already did; specs and events now match).
- **Skeleton loading** — `--surface-alt` blocks in place of tables
  while the first load is in flight; no centre spinners, no layout
  jump beyond the block itself.
- **Empty/error states** — teach the next action: what is missing,
  why, and a call to action to the relevant form/screen. Errors keep
  `role="alert"` and carry the API code + hint text from `api.ts`.

## Motion

State transitions only — hover, focus, expand, theme switch.
150–250ms ease-out (`ease-out` cubic-bezier(0.22, 1, 0.36, 1) family),
opacity/colour/border only, never layout properties. No entrance
choreography, no orchestrated page-load sequences. Under
`prefers-reduced-motion`, every transition and the skeleton pulse
collapse to instant.

## Theming

- `[data-theme="dark" | "light"]` attribute on `<html>` drives all
  colour tokens (`:root` defaults to dark).
- Initial theme, in order: stored `localStorage["nyx-theme"]` →
  `prefers-color-scheme` → **dark**. A tiny inline script in
  `index.html` applies it before first paint (no flash).
- The sidebar toggle (sun "Light" / moon "Dark" text + icon,
  `aria-label`) flips the attribute, persists to `localStorage`,
  and runs a 150ms colour transition that is disabled under
  `prefers-reduced-motion`.
- `<meta name="theme-color">` carries the matching browser-chrome
  colour per scheme (dark `#060b0e`, light `#ffffff`).

## Absolute bans (do not violate)

- Side-stripe borders (`border-left/right` >1px as colour accents).
- Gradient text (`background-clip: text` + gradient).
- Glassmorphism (decorative blur/glass cards).
- Ghost cards: 1px border **plus** wide soft shadow on one element.
- Border-radius >16px on cards/panels (12px is our ceiling); >12px
  anywhere except pills.
- Tiny uppercase tracked eyebrow kickers above sections.
- Numbered section markers (`01 / 02 / 03`) as scaffolding.
- Cream/sand body backgrounds; purple gradients; upsell/upgrade
  chrome; colour-only status; centre spinners; modals as a first
  resort (no modals at all in Studio today).

## Live mode

`.impeccable/live/config.json` targets the Vite SPA entry
(`ui/index.html`, HTML comment syntax). CSP detection returned
`null` (axum serve sets no CSP today), so no source patch was made;
if a CSP is added server-side later, live mode will need
`http://localhost:8400` allowed in `script-src`/`connect-src`.
