# Flows

End-to-end flows over the demo, one file per feature: `e2e/flows/<id>.mjs`, named after its spec in [docs/specs](../../docs/specs/).

A flow file can export:

- `a11y`: extra routes for the accessibility audit (`e2e/a11y-demo.mjs`), in the same shape as its `ROUTES` entries: `id`, `route` and optional `steps` and `probe`. Ids must not repeat one already listed.
- `flows`: journeys with steps and expectations, run by `e2e/flows.mjs` (see [docs/testing.md](../../docs/testing.md) once it lands).

Demo fixtures for the same feature go in `demo/fixtures/features/<id>.ts` and its screenshots in `website/shots/<id>.json`, so features don't edit shared lists.
