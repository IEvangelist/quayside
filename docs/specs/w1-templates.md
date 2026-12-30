# Templates

Backlog id `w1-templates`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [w0-test-perf-infra](w0-test-perf-infra.md) |
| Touches | new page |

Why: WSL Container Desktop, featured by Microsoft, leads with templates, and Portainer and Yacht have them.
- Catalog `templates/catalog.json`, in the repository: id, name, category, description, images with tag and digest, platforms, ports, environment (generated secrets marked), volumes, health check, connection string patterns, docs link and license note. Stacks are Compose files under `templates/stacks/`.
- First set: PostgreSQL, MySQL, MariaDB, SQL Server (x64 only), MongoDB, Valkey, RabbitMQ, Kafka (KRaft), NATS, Mailpit, MinIO, Keycloak, Azurite, the Cosmos DB emulator (Linux), the Service Bus and Event Hubs emulators, LocalStack, the Aspire dashboard, Jaeger and Grafana's OTEL-LGTM, plus two stacks: PostgreSQL with pgAdmin, and Kafka with a UI.
- Templates page (`#/templates`): rows grouped by category, each with an icon, name, one line, and platform and engine lamps. Launch… asks for a name, picks free ports, generates credentials and keeps them in the keyring, offers to keep data in a volume, and starts now. After launch, a connection panel shows connection strings (masked until shown, copyable), Open in Browser, and links to the app or container. Launching the same template again gives it its own name, ports and volumes.
- `scripts/templates-refresh.mjs` updates digests. It's run by hand after changing a tag; `--outdated` lists images whose repository has a newer tag of the same kind, and `.github/workflows/template-tags.yml` runs `--bump` every week and opens a pull request moving them to it.
- MCP toolset `templates` with `list_templates` and `launch_template` (asks first). CLI `quayside templates`.
- Tests: catalog schema and digest pin tests; flows (launch PostgreSQL and copy its connection string); live (launch Valkey on each engine); DOM. Performance: the catalog is a lazy chunk. Docs: a new `templates` page. Shots `templates`, `template-launch`, `template-connection`. CHANGELOG.

## As built

- The catalog is `templates/catalog.json` with `catalog.schema.json`: 22 templates in 6 categories, 4 of them Compose files in `templates/stacks/` (the Service Bus and Event Hubs emulators, PostgreSQL with pgAdmin, Kafka with a UI). `scripts/templates-refresh.mjs` pins each image to its index digest and records its platforms and download size per processor; it's run by hand, `--check` fails when a tag has moved, and a weekly workflow (`template-tags.yml`) runs `--bump` to move to newer tags. In the app, **Check for Newer Versions** on the Templates page (`templates_newer_tags`) finds the same newer tags, and the Launch dialog can run one instead of the pinned image.
- MinIO's image left Docker Hub in September 2026 and isn't maintained, so RustFS 1.1.0 is the S3 store. LocalStack has needed an auth token since March 2026, so its template takes one typed into the Launch dialog. The Cosmos DB emulator (vnext) has no license to accept; SQL Server and the Service Bus and Event Hubs emulators do.
- Commands in `src-tauri/src/templates/`: `templates_catalog`, `templates_plan`, `templates_launch` (a cancellable job reporting steps, download progress and Compose output over a Channel), `templates_launches`, `templates_reveal`, `templates_remove` and `templates_newer_tags` (newer tags of the same kind for each single-image template, kept in memory for six hours; the window calls it only on **Check for Newer Versions** or when automatic image update checks are on). They take a `Backend` and the data folder, so the CLI can call them, and `quayside templates list|launch` ([w1-cli](w1-cli.md)) does.
- Ports publish on 127.0.0.1 unless **Reachable from other devices** is on. A license's acceptance (`ACCEPT_EULA=Y`, or `QS_ACCEPT` in a stack) is set only when the person ticks the box, and `templates.json` remembers it per template.
- Passwords are 24 random characters with upper and lower case and digits, which SQL Server requires. One credential store entry per launch, `Quayside/templates/<launch id>`, holds them as JSON. A stack gets them as `QS_` variables when its Compose file is read (`engine::compose::variables`), so they're never written to disk.
- A launch is ready when its health check passes, or without one, when its port answers (HTTP for templates with a path). A container that stops or reports unhealthy fails the launch with its last 30 log lines, secrets scrubbed; one that isn't ready in time (3 to 7 minutes) is launched with a warning. Failure and Cancel remove what the launch made and keep the images.
- A template needs an image for this computer's processor (SQL Server and the Service Bus emulator are x64 only), and Apple's containers can't run a stack that waits on `service_healthy`.
- MCP: the `templates` toolset, `list_templates` and `launch_template`, which asks first through `confirm.rs`. Agents never see a secret and can't accept a license or type a token. `CATALOG_BUDGET` rose from 41,000 to 42,000 bytes after trimming `compare_images` and `image_efficiency`.
- `templates::live::launches_valkey` runs on every engine: 17.3 s on WSL Containers 3.1.0 and 37.8 s on Docker Desktop 29.10.2, each with the download, and it passes on rootless Podman 6.2.1 in `live.yml`.
- Flows in `e2e/flows/w1-templates.mjs`, DOM tests in `src/test/templates.dom.test.tsx`, and demo scenarios `w1-templates-launched`, `-arm`, `-fail` and `-slow`. Shots `templates`, `template-launch`, `template-license` and `template-connection`.
