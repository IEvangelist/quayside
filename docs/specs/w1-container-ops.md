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

## As built

- The backend is a module, `src-tauri/src/engine/ops/`: `mod.rs` (capabilities, rename, commit), `duplicate.rs`, `export.rs`, `commands.rs`, `tests.rs` and `live.rs`. Capabilities `containers.rename`, `containers.duplicate`, `containers.commit`, `containers.commitDetails` and `containers.export` say what each engine can do; Apple's containers can't rename, and commit there takes no message, author or pause.
- WSL Containers 3.1 has `export` but no `rename` or `commit`, so all three run on the `dockerd` in its session (`wslc system session run docker`). `wslc list` keeps a renamed container's first name, so renames are kept in `wslc-renamed.json` in the data folder until the container is gone. A commit there clears the `com.microsoft.wsl.container.metadata` label, which the daemon would copy into the image.
- Duplicate reads `inspect` (merged with the session daemon's on WSL Containers, whose own inspect leaves out most host settings) and the image's, so it copies what the container was created with and leaves the image's defaults to the image. The dialog shows the plan first: a free name (`-copy`, `-copy-2`), each port on its address at the next free host port (found by connecting and binding on 127.0.0.1 only), and each named volume shared, copied or empty, under a free name. It also lists what comes along and what's left out (Compose's labels, network aliases). A failed step removes the copy and its new volumes. Sandboxes are refused. With a volume to copy, a duplicate took 2.5 s on WSL Containers and 3.7 s on Docker Desktop, with the reads run together.
- Export writes to `<file>.partial` in 256 KiB chunks through a 1 MiB buffer, reports progress every 100 ms against `inspect --size` (none on Apple; read before the export on Podman, which locks the container while it exports), and renames the file when it ends. Cancel ends the engine's process and removes the partial file. Activity shows a byte track, and the save dialog runs in the app only.
- The MCP toolset `containers` has `rename_container` and `commit_container`, which check their input before asking. The catalog budget went from 41,500 to 42,500 bytes for them.
