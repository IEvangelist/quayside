# Flows

End-to-end flows over the demo, one file per feature: `e2e/flows/<id>.mjs`, named after its spec in [docs/specs](../../docs/specs/). `core.mjs` holds the journeys Quayside had before the backlog. [docs/testing.md](../../docs/testing.md#flows) describes every key, target and step.

A flow file can export:

- `flows`: journeys with steps and expectations, run by `e2e/flows.mjs` (`pnpm flows --only <id>`).
- `a11y`: extra routes for the accessibility audit (`e2e/a11y-demo.mjs`), in the same shape as its `ROUTES` entries: `id`, `route` and optional `steps` and `probe`. Ids must not repeat one already listed.

Demo fixtures for the same feature go in `demo/fixtures/features/<id>.ts`, with its scenarios, and its screenshots in `website/shots/<id>.json`, so features don't edit shared lists.
