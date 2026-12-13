# Nyx single-image deployment: `nyx serve` (REST + MCP + Studio + scheduler).
# Phase 0 skeleton — not built in Phase 0 CI; Phase 4 owns publishing,
# multi-arch builds, SBOMs, and signing (repo-structure.md).
FROM rust:1.88-bookworm AS builder
WORKDIR /src
COPY . .
RUN cargo build --locked --release -p nyx-cli

FROM gcr.io/distroless/cc-debian12:nonroot
COPY --from=builder /src/target/release/nyx /usr/local/bin/nyx
EXPOSE 7410
ENTRYPOINT ["/usr/local/bin/nyx", "serve"]
