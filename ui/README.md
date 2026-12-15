# Nyx Studio (`ui/`)

Bundled web dashboard served by `nyx-server` under `/ui`: Jobs
viewer (live events + cancel), Datasets browser with export,
Schedules editor, Monitors with diffs. Locked stack: Vite + React +
TypeScript, hand-written CSS (no UI kit).

## Develop

```bash
npm ci
npm run dev        # Vite dev server; proxies /v1, /mcp, /healthz to
                   # a local `nyx serve` on http://127.0.0.1:7410
```

Start a serve in another terminal (`nyx serve` — loopback binds run
in implicit-owner mode, no token needed), then open the Vite URL.

## Build + embed

```bash
npm ci
npm run build      # tsc --noEmit + vite build → ui/dist/
```

`nyx-server` embeds `ui/dist/` at compile time via `rust-embed`
(`#[folder = "../../ui/dist"]`), so **build the UI before building
the binary** for embedded assets to be the real bundle. The
committed `ui/dist/index.html` is a placeholder ("Studio is built by
ui.yml") so `cargo build` always compiles without a prior UI build;
`.gitignore` ignores `ui/dist/*` except that placeholder. CI
(`.github/workflows/ui.yml`) builds `dist/` first, then cargo, then
smoke-serves `/ui/`.

Serving rules (nyx-server): hashed assets under `/ui/assets/` are
`Cache-Control: public, max-age=31536000, immutable`; the index
shell is `no-cache`; extensionless paths fall back to the index
(single-page app). Content types are mapped explicitly
(html/js/css/svg/json/png/ico/woff…).

## Auth token

The header token field stores `nyx_token` in `localStorage` and
sends `Authorization: Bearer <token>` on API fetches. Blank =
loopback implicit-owner mode (no header). Notes:

- Job-event streaming uses `EventSource`, which cannot send headers;
  with a token set it will 401 and the Jobs screen falls back to
  authenticated polling automatically.
- Artefact downloads fetch as blobs with the auth header (no
  bare-anchor downloads), so token mode works there too.

## Tests

```bash
npm run typecheck
npx playwright test   # e2e; needs NYX_UI_URL + NYX_FIXTURE_URL
                      # (wired by the ui-e2e CI job; see
                      # tests/e2e/u11-smoke.spec.ts — the scripted
                      # U11 substitute, not the scored U11 run)
```
