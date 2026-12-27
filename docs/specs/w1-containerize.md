# Containerize a folder

Backlog id `w1-containerize`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [w0-test-perf-infra](w0-test-perf-infra.md) |
| Touches | craft, builds |

Why: `docker init` exists, and Quayside's Dockerfile checks already know what a good Dockerfile looks like.
- `src-tauri/src/craft/scaffold.rs` detects the stack and shows its evidence: Node (package.json, lockfile; Next, Vite, Express, Nest), Python (pyproject or requirements; FastAPI, Django, Flask), Go, .NET (ASP.NET, worker), Java (Maven or Gradle; Spring Boot), Rust, PHP and Ruby (Rails).
- It generates a multi-stage Dockerfile (base from `craft/bases.rs`, a non-root user, cache mounts, a health check where one makes sense), a `.dockerignore`, and a `compose.yaml` with ports, an env file and `develop.watch` rules from `watch/propose.rs`. Every generated Dockerfile passes the 43 checks with no problems, enforced by a test.
- Builds > Containerize a Folder… (also in the palette and the Apps empty state): pick a folder; read the detection report (stack, versions, entry point, evidence); adjust choices (base family, port); preview each file with the workbench's findings inline; Write Files (a diff when files already exist, and nothing is overwritten without one); then Build and Run, which opens the app graph with Watch on. With AI on, Refine with AI proposes diffs.
- MCP toolset `craft` with `propose_container_files` (read) and `write_container_files` (asks first). CLI `quayside init [path]`.
- Tests: golden files per stack from sample folders in `samples/containerize/`; the zero-problem check; flows; live (build and run the Node sample). Performance: detection under 300 ms on a 10,000-file repository (a walk that honors ignore files and limits depth). Docs: a new `containerize` page; `builds.md`. Shots `containerize-detect`, `containerize-preview`. CHANGELOG.
