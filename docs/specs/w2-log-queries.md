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
