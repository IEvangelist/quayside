# Feature fixtures

One file per feature, `<id>.ts`, named after its spec in [docs/specs](../../../docs/specs/). Export `handlers`, a map of command name to handler in the same shape as `handlers.ts`, and use the helpers in `../plumbing.ts` for jobs, events and timelines.

`handlers.ts` merges every file here. A command already answered elsewhere is reported in `featureConflicts`, and `src/test/demo.test.ts` fails on it.

Scenarios read `scenario` from `../world.ts` and start with the feature's id, such as `?scenario=labs-locked`.
