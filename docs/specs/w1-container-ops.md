# Rename, duplicate, commit and export

Backlog id `w1-container-ops`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [w0-test-perf-infra](w0-test-perf-infra.md) |
| Touches | containers |

- Rename (where the engine has it; otherwise Not supported, with the reason), Duplicate (same settings, a new name and free ports), Commit to Image (name, message, author, and pause while committing), and Export Filesystem (tar, through a save dialog, with progress).
- In the row menu, the detail header and the palette. MCP toolset `containers` with `rename_container` and `commit_container` (both ask first).
- Tests: unit, live on each engine, flows, DOM. Performance: export streams with progress and Cancel. Docs: `containers.md`; compatibility rows. Shots `container-commit`. CHANGELOG.
