# Dev Containers as apps

Backlog id `w2-devcontainers`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [w0-test-perf-infra](w0-test-perf-infra.md) |
| Touches | appmodel (new provider) |

Why: 43.3 million installs of the Dev Containers extension; Docker removed Dev Environments; [docker/desktop-feedback#227](https://github.com/docker/desktop-feedback/issues/227).
- A third app provider: containers labeled `devcontainer.local_folder` and `devcontainer.config_file`, plus `.devcontainer/devcontainer.json` (or `.devcontainer.json`) in folders opened in Quayside, parsed as JSONC: the image, Dockerfile or Compose file, features, forwarded ports and lifecycle commands.
- The Apps list shows them with a DEV CONTAINER chip. Actions: Open in VS Code (the `vscode-remote://dev-container+<hex path>` URI); Rebuild (through the `devcontainer` CLI when it's installed, with install steps when it isn't); Stop; Remove; and the usual logs and terminal.
- Tests: JSONC fixtures, label discovery, flows, DOM. Docs: a new `dev-containers` page. Shots `apps-dev-container`. CHANGELOG.

## As built

- The backend is a module, `src-tauri/src/devcontainers/`: `mod.rs` (discovery, keys, folders opened in Quayside), `jsonc.rs`, `config.rs` (what a devcontainer.json says), `paths.rs`, `vscode.rs`, `tool.rs` (the Dev Container CLI), `actions.rs`, `commands.rs`, `tests.rs` and `live.rs`. A dev container is an `AppModel` with `ProviderKind::Devcontainer` and a `devcontainer` block beside it, so the Apps list, the Graph and the app tabs read it as they read the other providers; Compose and Kubernetes apps list and act as before.
- Every engine's container list fills `Container.devcontainer` from the two labels. `devcontainers_list` makes one container list call and reads each dev container's devcontainer.json off the async runtime; the Apps page asks for it once a minute. A dev container's key is a hash of its folder and devcontainer.json, folded so `C:\src\app`, `c:/src/app` and `/mnt/c/src/app` are one key.
- A Compose dev container claims its Compose project: the Apps list shows it once, as the dev container, and Stop, Start and Remove go through the Compose runner. Its change timeline subject is the Compose project; any other dev container's is `dev-container-<key>`, so a rebuild's new container continues the same history.
- `jsonc.rs` is a parser of its own rather than a JSONC crate: it keeps the line and column of a mistake, says what's wrong in a sentence, and points a missing comma at the end of the line that needs it, where JSON parsers point at the next token. Files over 1 MB aren't read.
- Folders opened in Quayside are `devcontainers.json` in the data folder, newest first, at most 30 (fixture `src-tauri/tests/fixtures/v0.12.0/devcontainers.json`). Rebuild adds its dev container's folder before it starts, since the CLI removes the old container before the new one exists.
- Open in VS Code runs `code --folder-uri vscode-remote://dev-container+<hex>/<workspace>`: the hex is the folder's path, or for a configuration other than the folder's default, a JSON object with `hostPath` and `configFile`, as the Dev Containers extension writes it. Unit tests hold the link and the command; no test starts VS Code.
- Rebuild runs `devcontainer up --workspace-folder <folder> --config <file> --log-format json --docker-path <cli>`, adding `--remove-existing-container` when there's a container and `--build-no-cache` when asked, and reads the JSON log into steps. On Docker Engine, Docker Desktop and Podman, `<cli>` is the engine's own CLI, with `DOCKER_CONTEXT` or `DOCKER_HOST` for the context or host Quayside uses. WSL Containers and Docker Engine in a WSL distro go through Quayside's Docker API with the docker CLI. An Apple engine needs Quayside's docker CLI set up first. Cancel stops the CLI's whole process tree.
- Start, Stop, Remove and Rebuild are one command, `devcontainer_job`, run as an Activity job, credited with `timeline::acting` like Apply Changes. The MCP toolset `devcontainers` has `list_dev_containers` and `rebuild_dev_container`, which asks first and is credited to the agent.
- No flag: the provider adds a list call a minute to the Apps page and nothing to other pages, and its page is a lazy route.
- An alert rule on a dev container ([log-alerts-everywhere](log-alerts-everywhere.md)) names it by folder and configuration file and keeps its key; the runner covers whichever running container carries those labels (for a Compose dev container, its project's containers), so Rebuild's new container is followed and the old one's follow stops.
