import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// Studio is served by nyx-server under /ui (embedded at build time).
// `npm run dev` proxies API calls to a local `nyx serve` on :7410.
export default defineConfig({
  plugins: [react()],
  base: "/ui/",
  build: {
    outDir: "dist",
    // Never inline assets as data URIs: every bundled file is emitted
    // as a hashed file under dist/assets/ so the embedded responder
    // can serve it with immutable caching (e.g. the sidebar logo).
    assetsInlineLimit: 0,
  },
  server: {
    proxy: {
      "/v1": "http://127.0.0.1:7410",
      "/mcp": "http://127.0.0.1:7410",
      "/healthz": "http://127.0.0.1:7410",
    },
  },
});
