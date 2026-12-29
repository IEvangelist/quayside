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

## As built

- Thirteen command files in `src-tauri/src/cli/commands/`, each a `COMMAND` as w1-cli laid out: `apps`, `container`, `debug`, `devcontainers`, `gpus`, `networks`, `remote`, `doctor`, `trace`, `mirrors`, `proxy`, `bake` and `builders`. `logs` takes `-q`. Containerize a Folder already had `quayside init`. Dev Containers landed after this spec without a command and got `devcontainers` (list, rebuild, open in VS Code).
- Each method calls the Tauri command the window calls, with `Caller::current()`: `apps_list`, `app_open`, `app_preflight` and `app_job`; `container_rename`, `container_duplicate_plan`, `container_duplicate`, `container_commit` and `container_export`; `networks_list`, `network_space`, `network_suggest_subnet` and `network_create`; `remote_engines_check`, `remote_engine_test`, `remote_engine_trust`, `remote_engine_add` and `remote_engine_remove`; `netdiag_doctor_context`, `netdiag_doctor` and `netdiag_trace`; `registry_mirrors_engine_status` and `registry_mirror_test`; `network_status`, `network_engine_status`, `network_containers_status` and `network_test`; `gpu_host`, `gpu_engine` and `gpu_check`; `bake_read` and `bake_run`; `buildx_builders`, `builder_plan`, `builder_create`, `builder_use`, `builder_remove` and `buildkit_history`; `devcontainers_list`, `devcontainer_open_folder`, `devcontainer_job` and `devcontainer_open_vscode`. `engine::debug::ready` came out of `container_debug_shell`, so `quayside debug` prepares the toolbox or the copy as the window does, then runs the shell in the terminal itself; the app removes what it made once the command hangs up.
- Shared pieces: `server::Request::job` gives a command a job id and cancels that job when the command hangs up, which is how Ctrl+C reaches it, retrying until the command has registered it. `Request::channel` turns a Tauri `Channel` into notes, so a command reports to the terminal as it reports to the window. `client::Ctx::session` keeps a request open while something runs in the terminal. `cli::steps` prints the step timelines that Network Doctor, trace, the connection tests, GPU checks, builders and rebuilds share, each step once as it settles, then the verdict. `term` shows a transient progress line on a terminal, and `args` takes repeated options and any number of words (`Arg::many`).
- `logs -q` checks the query with `logquery::check` before asking the app, so a mistake gets its caret without Quayside running. The app folds lines into entries with the log alerts' `Reader` and keeps those the compiled query matches. It's a method of its own, `logs.query`, so an older app says it doesn't have it rather than ignoring the query.
- Asking first follows the window: a command asks where the window confirms, or before it deletes, replaces or pulls something. Start, stop, restart, rename, commit, `builders use` and `networks create` don't ask. A host key nothing trusts yet is trusted after a yes, or when `--host-key` names its fingerprint; a different fingerprint is declined, with code 7.
- Exit codes: a failed trace, Network Doctor run or Bake target exits with 1; an app, container, builder, remote engine or dev container that isn't there with 5, before anything is pulled; a stopped engine with 4; no GPU check for the engine, or a BuildKit before 0.29, with 6; and `debug` with its shell's code. `bake_run` ends a run with a failed target in an error, after its last report, so `bake.run` answers with that report (`Request::channel_seeing` keeps it): the terminal still gets each target's result and `--json` the whole report.
- Tests: `cli/tests/sweep.rs` runs every new command against a fake app on a real pipe: tables, `--json`, asking and a script without `--yes`, declining, typos, help for each and Tab completion, and a hand-written server for the debug shell's hang-up. `args` (repeated options, `Arg::many`, option values before a subcommand) and `steps` have unit tests. There's no new route or Tauri command, so no flow, demo handler or screenshot: the window's one change is the Tab completion hint in Settings > Command line.
- No polling: each command is one request, and those that follow a job get its reports as notes.
