# Nyx brand assets

## Chosen mark

- **Master:** [`nyx-logo.png`](nyx-logo.png) — 1254 × 1254 PNG, square
  tile with its own deep ink-navy background. This is the canonical
  logo file; do not crop, recolour or rebuild it from other variants.
  It is a byte-identical copy of the selected exploration file
  `v3-n-monogram.png` as supplied for review (SHA-256
  `3dcc08c450d473035d2147a9c050fb520be149103f72fa7538e85a485ff1a83b`).
- **Concept:** a bold capital **N** monogram in moon-silver. The
  diagonal of the N sweeps down and curves into a crescent moon in
  the lower counter of the letter, and a small four-point star sits
  in the navy negative space inside that crescent.
- **Colours** (sampled from the master image pixels, December 2026;
  the raster background and letterforms have slight tonal variation,
  so treat these as representative values, not flat-print specs):
  - Deep ink-navy background: approximately `#090e21`
  - Moon-silver letterform: approximately `#d8dfea`
  - Steel-blue star accent: approximately `#5b8abc`

## Derivatives

Downscaled from the 1254 × 1254 master with Lanczos resampling:

| File | Size | Use |
|---|---|---|
| `favicon-32.png` | 32 × 32 | Browser tab favicon (primary) |
| `favicon-16.png` | 16 × 16 | Browser tab favicon (small) |
| `apple-touch-icon.png` | 180 × 180 | Apple touch icon |

Studio copies live in `ui/public/` (`favicon.png` is the 32 × 32
file, plus `favicon-16.png` and `apple-touch-icon.png`) so Vite
copies them to the `dist/` root and `nyx serve` can serve them under
`/ui/`. The sidebar wordmark uses `ui/src/assets/nyx-logo.png`, a
56 × 56 derivative (2× for the 28px display size). Always derive
further sizes from `nyx-logo.png`, never from a derivative.

## Usage rules

- **Clear space:** keep clear space on all sides at least the height
  of the star in the mark. Do not place type, rules or other marks
  inside that space.
- **Minimum size:** 24px (digital) for the master mark as a logo.
  Do not use the master below 24px; use the pre-made favicon
  derivatives for browser chrome instead.
- **Do not alter the mark:** no recolouring, rotation, stretching,
  outlines, shadows, gradients or other effects. Do not separate
  the letterform from its navy tile or redraw the mark.
- **Backgrounds:** use the mark as-is on its navy master tile, or on
  dark surfaces. On light backgrounds, still use the square navy
  tile as-is — the tile is part of the mark; do not strip or
  recolour its background to blend in.

## Exploration record

Eight variants (v1–v8) were reviewed; v3 was selected and adopted
above as [`nyx-logo.png`](nyx-logo.png). The remaining exploration
files (`v1-crescent-threads.png`, `v2-owl-crescent.png`,
`v4-thread-crescent.png`, `v5-bold-crescent.png`,
`v6-fierce-owl.png`, `v7-night-eye.png`,
`v8-shield-crescent.png`) are not retained in this repository —
they were untracked working files and were lost from the working
tree during concurrent work before they could be committed. They
were never approved marks; if the originals resurface they should
be restored under `brand/archive/` as a record only.

- Round 1 — delicate thread/line marks (v1, v2, v4): too delicate —
  the fine thread and line work would not hold up at small sizes
  for a tool brand.
- Round 2 — literal/metallic emblems (v5, v6, v7, v8): too literal
  and metallic for a tool brand — brushed-metal crescents, a
  faceted owl, a radiant eye and a shield read as fantasy/game
  emblems rather than a precise software mark.
- Selected (v3, `v3-n-monogram.png`): the flat, bold N monogram —
  calm, legible at small sizes, and unmistakably “N” before any
  night symbolism. Canonical copy: [`nyx-logo.png`](nyx-logo.png).
