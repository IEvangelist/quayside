# One stack per git worktree

Backlog id `w3-parallel-stacks`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | `parallel-stacks` |
| Depends on | [w1-endpoints](w1-endpoints.md), [w0-flags-policy](w0-flags-policy.md) |
| Touches | compose-runner, appmodel |

Why: coding agents work in parallel worktrees, and each needs its own copy of the stack. This is a hypothesis; no issue asks for it directly.
- A Compose file opened from a git worktree (a `.git` file pointing into `worktrees/`) becomes a stack keyed by repository and worktree, with:
  - the project name `<project>-<branch>`;
  - host ports remapped to stable free ports per worktree, kept in `apps.json` and shown as "web 3000 -> 43000";
  - volumes per stack;
  - with local domains on, names like `<service>.<branch>.<project>.localhost`;
  - optional `QUAYSIDE_PORT_<SERVICE>` variables that tell services their URLs.
- Apps groups stacks under their repository with WORKTREE chips. An agent that calls `start_app` with a path inside a worktree gets that worktree's stack.
- A stack whose worktree is gone shows Missing, with Remove Stack and Its Volumes.
- Tests: deterministic port allocation, generated overrides, live (two worktrees of `samples/shop` side by side), flows, DOM. Docs: `apps.md`; `labs`. Shots `apps-stacks`. CHANGELOG.

## As built

- The backend is a module, `src-tauri/src/stacks/`: `mod.rs` (the stack, its record, `adopt`, starting and removing), `git.rs` (which checkout a folder is in, read from the files git writes, so it runs no program), `ports.rs`, `apply.rs` (names, ports, variables, labels and the Compose override), `commands.rs`, `tests.rs` and `live.rs`.
- `compose::load` and `compose::load_lenient` hand every project they read to `stacks::adopt`, so the Apps page, preflight, Watch, the MCP server and the command line see the same stack. Nothing becomes a stack before `stacks::init` has the data folder, which keeps tests and fixtures as they're written; this repository's own checkouts are worktrees.
- Ports: 90 blocks of 100 from 40000. A stack's home block is FNV-1a of its repository's folder and git's name for the worktree, modulo 90; it takes the first block from there that holds no other stack's port, and each port keeps the last two digits it asked for where it can, else the next free one. What a stack was given is kept with its app in `apps.json` (a `stack` field on the app's entry, which versions before 0.12.0 skip), so it's the same after a restart and on every engine. A port the file publishes without an address gets 127.0.0.1; nothing binds another address.
- Before a stack starts (`apps::up`), `stacks::settle` asks the engine for its containers, and `host_port_owners` and Windows' reserved ranges about the stack's ports and the rest of its block. A port another program holds or Windows reserved moves to a free one in the block, protocol by protocol, and only that one; ports the stack's own running containers hold count as its own. The start's output says what moved and why, and the record keeps the new port.
- Names: `<project>-<branch>`. A file at a worktree's top that doesn't set `name:` takes the repository's name; a detached HEAD takes git's name for the worktree; a name another stack holds gets the worktree's name, then a number. The record keeps the branch the stack was made on, so a branch change doesn't rename it. Networks and volumes not marked external become `<stack>_<key>`, and a `container_name` gets the branch after it, `network_mode: container:` references included.
- Variables: `QUAYSIDE_PORT_<SERVICE>` (the service's first published port) and `QUAYSIDE_PORT_<SERVICE>_<PORT>` (`_UDP` after a UDP one) in every container a stack starts, unless the file sets them. `apps::run_spec` adds them, rather than reading the file copying them into every service, and the config hash takes in the stack's ports, so a port that moves recreates every service that hears it. A file that uses them in `${…}` is read again with them, so its defaults apply outside a stack.
- Local domains: while `local-domains` is on, each service with a published port gets the label `dev.quayside.domain=<service>.<branch>.<project>.localhost` and the stack lists the names. Routing them is [w3-local-domains](w3-local-domains.md)'s.
- With the flag off nothing new becomes a stack; a file whose stack `apps.json` keeps still runs as that stack, names and ports included, until it's removed.
- Commands: `stack_override(file)` writes `<data>/stacks/<name>.yaml` (ports through `!override`, Docker Compose 2.24 or later) and returns the `docker compose` command that merges it; `stack_remove(engine, name)` runs `down` with volumes as an Activity job, from the networks and volumes the record names when the compose file went with the worktree, then forgets the record and deletes the override.
- UI (`src/components/Stacks.tsx`, calls in `src/lib/stacks.ts`): a bay per repository with a stack on the Apps page, the WORKTREE chip, each stack's branch and moved ports under its name, Worktree missing with Remove Stack and Its Volumes…, a stack page's Worktree and Stack ports tiles (open a running port, Copy Compose Command), and with the flag off an info banner on a worktree's app with Turn On in Labs.
- MCP: `start_app` takes a path; in a worktree it starts that worktree's stack, and the request names the stack and its ports. A `stacks` toolset has `get_stack`, and `list_apps` gives each stack's branch and ports.
- Tests: unit (allocation; two worktrees never collide and keep their ports; a taken port moves only that one; the override's text; names; variables; the flag off; the 0.12.0 `apps.json` fixture), MCP (`start_app_with_a_path_in_a_worktree_starts_its_stack`), DOM, 8 flows, and live (`stacks::live::two_worktrees_of_the_shop_run_side_by_side`: git worktrees of `samples/shop` in a temp folder, started with a program already holding one of their ports, each answering on its own ports with its own volume, all removed afterwards). Benches `stacks/adopt_200_services` and `stacks/outside_a_worktree`, with the budgets in [performance.md](../performance.md#parallel-stacks). Docs: `apps.md`, `labs.md`, `mcp-server.md`, `privacy.md`, `troubleshooting.md`. Shots `apps-stacks`, `app-stack`.
