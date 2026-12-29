# Log queries and alert rules

Backlog id `w2-log-queries`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | `log-alerts` (alert rules only) |
| Depends on | [w0-flags-policy](w0-flags-policy.md), [w0-test-perf-infra](w0-test-perf-infra.md) |
| Touches | logs |

Why: Dozzle (15,236 stars) has SQL over logs and alert rules.
- A query field in the log viewer: words, `level>=warn`, `service:api`, `field=value`, `field~regex`, `duration_ms>500`, `-word`, quoted phrases and `@-15m` time ranges, with field suggestions from parsed entries.
- A summary panel: count over time by level, top values of a field, and percentiles of a numeric field. Saved queries per app.
- Queries compile to predicates in the Rust log engine (`engine/logs.rs` already parses structure) and apply to both the buffer and the live stream.
- Alert rules (flag): a query plus a threshold (at least N matches in M minutes, or none for M minutes) per container or app, raising a notification and an insight, and optionally calling an HTTPS webhook through the HTTP layer. Rules run only on followed containers.
- Tests: parser property tests; benches (a query over 100,000 lines in under 150 ms); flows; DOM. Docs: the logs sections of `container-details.md` and `app-details.md`; `labs`. Shots `logs-query`, `logs-alert-rule`. CHANGELOG.

## As built

- The language and views live in `src-tauri/src/logquery` (the lexer, the parser, compiled predicates, per-tab views, summaries and saved queries); `engine/logs.rs` still reads each line's structure. Each follow feeds its tab's view, which numbers lines and marks whether each one's entry matches, so the window keeps its render budget with a query set. Setting a query answers with a bitmap of the lines held. The window's highlighting reads the same lexer cases as the backend (`logquery/tokens.json`).
- `field:value` is contains (numbers compare whole), `=` exact with `*` globs, `!=` and `!~` also match entries without the field, and a `name:value` that isn't a field on that line is searched as text, so `localhost:8080` works. Fields are found by name, in any case, or by the last part of a dotted name.
- Saved queries belong to an app (shared with its containers' tabs) or a standalone container, in `log-queries.json`. A Kubernetes app's saved queries use its `k8s/<namespace>/<name>` id.
- Alert rules (`src-tauri/src/logalerts`) are in `log-alerts.json`, with a webhook's address in the credential store. Rules on an app cover its containers by Compose project. Rules on Podman pods, dev containers and Kubernetes apps came with [log-alerts-everywhere](log-alerts-everywhere.md). A rule counts from when Quayside starts following, which on WSL Containers is `--since` the current second, since it refuses `--tail 0`; that fix also lets a Logs tab pick a restarted container back up there.
- Settings > Alert rules lists every rule. Agents get `query_logs` and `get_log_alerts` (Labs) in a `logs` toolset. Shots also cover `logs-summary`.
