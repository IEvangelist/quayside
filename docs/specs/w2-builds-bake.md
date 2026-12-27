# Bake, builders and build cache options

Backlog id `w2-builds-bake`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [w0-test-perf-infra](w0-test-perf-infra.md) |
| Touches | builds |

- Bake: find `docker-bake.hcl`, `docker-bake.json` or a Compose file; read targets and groups with `docker buildx bake --print`; show them in the graph frame; run the chosen targets with step progress per target; each target joins the build history.
- Builders: create (docker-container driver with platforms, remote BuildKit over TCP or SSH, Kubernetes driver), remove, set default, bootstrap and inspect. Podman and Apple say why they have none.
- Cache, in the Build dialog's Advanced section: cache from and to (a local folder, a registry reference, inline), and BuildKit history (`buildx history` list, inspect, export and import where the CLI supports it).
- Tests: `--print` fixtures, live (a Bake sample on Docker), flows, DOM. Docs: `builds.md` (Bake, builders, cache). Shots `builds-bake`, `builders-create`. CHANGELOG.
