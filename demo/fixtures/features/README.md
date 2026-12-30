# Feature fixtures

One file per feature, `<id>.ts`, named after its spec in [docs/specs](../../../docs/specs/). Export `handlers`, a map of command name to handler in the same shape as `handlers.ts`, and use the helpers in `../plumbing.ts` for jobs, events and timelines.

A feature that changes what the shared commands answer exports a hook instead of a handler: `appList(list)` returns the app list `apps_list` answers with the feature's apps added or changed (after every feature's `apps`, below), and `projects(path)` returns the project for a compose file of its own (`app_open`, `app_load`), or `undefined` for one it doesn't know.

A feature that brings an engine of its own (Windows containers) also exports `engines`, a function returning the engines it adds while it's on, and `worlds`, its own handlers by engine kind: a command that names that engine (`engine`, or `kind` for an `engine_*` command) is answered from there first, so its containers and images show while it's in use.

`handlers.ts` merges every file here. A command already answered elsewhere is reported in `featureConflicts`, and `src/test/demo.test.ts` fails on it.

A handler can return its own lists and change them later: `../mock.ts` hands the app a copy of every result, as Tauri's IPC does, so the app sees a change only through a new call, and tables that keep their rows until the data changes see it then.

Scenarios read `scenario` from `../world.ts` and start with the feature's id, such as `?scenario=labs-locked`. Declare each one in `scenarios`, an export mapping its id to what it shows: flows check theirs against it, and two files claiming one id fail `src/test/demo.test.ts`. `../params.ts` reads the other switches flows set: `flagOn(id)` for `?flags=`, `policy` for `?policy=`. When a fixture can't use a switch, such as a policy name it doesn't define, it calls `problem(text)` from there, and a flow that set it fails before its first step. [docs/testing.md](../../../docs/testing.md#demo-switches-and-scenarios) has an example.

A fixture that shows what a managed policy sets reads it with `rawPolicy()` or `policySection(name)` from `../policy.ts`, which knows the named policies (`?policy=org`) as well as JSON ones. To lay a policy over a command another file answers, export `wraps`: command name to a function that takes the handler in place and returns the one to use. `w3-enterprise.ts` wraps `network_status`, `mcp_status` and the AI settings this way.

A feature that needs an app of its own in the Apps list exports `apps` (`FeatureApp` in `../plumbing.ts`): the compose file it opens from, the app model, and the project `app_load` returns for that file. Return null from `app` while the feature's switch is off, so other flows see the list they expect.
