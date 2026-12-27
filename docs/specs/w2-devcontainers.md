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
