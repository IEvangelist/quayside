# Shop

A page and an API in one `compose.yaml`, small enough to run from several git worktrees at once. It's the app behind [Parallel stacks](../../website/content/docs/apps.md#parallel-stacks), and the live tests run two worktrees of it side by side (`src-tauri/src/stacks/live.rs`).

| Service | Image | Port | What it does |
|---|---|---|---|
| `web` | `busybox:1.37` | 8080 | Serves `web/index.html`, with the API's address written into it |
| `api` | `busybox:1.37` | 3000 | Answers `/health` from a file in its `data` volume |

## Try it

1. Copy this folder into a git repository of its own and commit it.
2. Add two worktrees: `git worktree add ../shop-cart -b feature/cart` and `git worktree add ../shop-login -b fix/login`.
3. In Quayside, turn on **Parallel stacks** in **Settings** > **Labs**.
4. Open each worktree's `compose.yaml` on the **Apps** page and start both.

Each copy runs as its own stack: `shop-feature-cart` and `shop-fix-login`, with its own network, its own `data` volume, and its own host ports on 127.0.0.1. The page says which port its API got, because `API_URL` reads `QUAYSIDE_PORT_API` when Quayside reads the file, and which port the page is on, from `QUAYSIDE_PORT_WEB` in the container's environment. Quayside sets both in a stack. Outside a stack the same file runs on ports 8080 and 3000.
