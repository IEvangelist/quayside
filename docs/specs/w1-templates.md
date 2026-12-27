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
- `scripts/templates-refresh.mjs` updates digests; it's run by hand.
- MCP toolset `templates` with `list_templates` and `launch_template` (asks first). CLI `quayside templates`.
- Tests: catalog schema and digest pin tests; flows (launch PostgreSQL and copy its connection string); live (launch Valkey on each engine); DOM. Performance: the catalog is a lazy chunk. Docs: a new `templates` page. Shots `templates`, `template-launch`, `template-connection`. CHANGELOG.
