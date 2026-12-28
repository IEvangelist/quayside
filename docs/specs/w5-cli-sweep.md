# The quayside command line for every feature

Backlog id `w5-cli-sweep`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [w1-cli](w1-cli.md) |
| Touches | cli |

Why: most features shipped with a `quayside` command (timeline, volumes, cluster, images, storage), and the rest are reachable only from the window or through MCP.
- Commands for the features that have none, each through the app's existing commands for that feature:
  - Bake, builders and BuildKit history: run a Bake file's targets, list, create, use and remove builders, and list a builder's history (behind the BuildKit 0.29 gate).
  - Network Doctor and Trace a Request: run either against a target and print its steps.
  - Registry mirrors and the proxy settings: list and test them.
  - Apps: list, up, down, start, stop and restart.
  - Container operations: rename, duplicate, commit and export.
  - Debug shells: open one in a container that has no shell.
  - GPUs: what this PC has and what the active engine can give containers.
  - Networks: create one with the options the dialog takes.
  - Remote engines: list, test, add and remove.
  - Log queries: `quayside logs` takes a query.
  - Containerize a Folder: propose the files for a folder, and write them.
- Every command follows [command-line.md](../../website/content/docs/command-line.md)'s conventions: `--json` on reads, the documented exit codes, asking first before a change unless given `--yes`, Ctrl+C cancelling a job, and Tab completion.
- Tests: fake-app tests over a real pipe in `cli/tests.rs` for every command, with help and usage errors. Docs: command-line.md's table, "Commands that ask first", exit codes and Tab completion, and a "From a terminal" section on each feature's page. CHANGELOG.
