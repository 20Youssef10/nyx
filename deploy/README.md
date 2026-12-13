# Deploy

Planned layout (repo-structure.md): `docker/Dockerfile` (single image,
`nyx serve`), `docker-compose.yml` (official quickstart: nyx + Postgres for
server mode), `k8s/` (manifests + community Helm chart — trigger-based
deferral, compose is the official quickstart), `nix/` flake for reproducible
dev environments.

Phase 0 ships the Dockerfile/compose skeletons below; they are not built in
Phase 0 CI. Image publishing (multi-arch, SBOM, signing) is Phase 4 release
work — platform cells publish as *supported* only after CI proof
(build + browser launch + contract tests), else labelled experimental.
