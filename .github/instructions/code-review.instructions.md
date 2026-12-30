---
applyTo: "**"
excludeAgent: "coding-agent"
---

# Code review

Review every line of the diff and the code it calls. Most pull requests come from outside contributors, so read them as you would a dependency you are about to ship: assume nothing has been run until the pull request shows it.

Label each comment with a severity:

- `blocking`: a bug, a security hole, a regression, a missing test for new behavior, an accessibility failure, or a missing screenshot.
- `should fix`: a real problem that can land in a follow-up if the author says so.
- `nit`: style or wording. Keep these few and batch them.

Point at the line, say what goes wrong and when, and suggest the fix. Skip praise and summaries of the diff.

## Correctness

- Trace the change through its callers. Check error paths, cancellation, empty and huge inputs, concurrent calls, and engines that are stopped, missing or slow (Docker, Podman, WSL Containers, Apple `container`).
- IPC shapes: a changed Tauri command or event payload must change both `src-tauri/` and `src/`, and `demo/fixtures/handlers.ts`.
- Persisted state: a changed state file or `localStorage` shape needs a migration and a fixture under `*/fixtures/<version>/`. Old fixtures stay untouched.
- Removed code: confirm nothing still calls it, including the demo, e2e scripts and the docs site.

## Tests

- New behavior has tests that fail without the change. Bug fixes have a regression test.
- Tests assert outcomes, not implementation. Flag tests that mock the thing under test or only check constants.
- Flag a pull request that changes behavior and touches no test file.

## Security

Quayside runs containers, spawns CLIs, holds registry and AI credentials, and exposes an MCP server. Check each of these when the diff touches them:

- Tauri commands (`src-tauri/src/lib.rs` handler list) and capabilities (`src-tauri/capabilities/*.json`): a new command validates every argument in Rust; never trust the webview. New permissions are as narrow as possible. Flag any widening of `tauri.conf.json`'s CSP.
- Process spawning (`std::process::Command`, `tokio::process::Command`): arguments go in as separate `.arg()` values, never through a shell string. Image names, container names, paths and tags from users or registries can start with `-` or contain shell metacharacters.
- Paths: anything joined from user, container or archive input is canonicalized and checked against its root. Watch for `..`, absolute paths, symlinks and Windows device names in tar and layer extraction.
- Untrusted data: registry manifests, image labels, container logs, compose files and Kubernetes objects are attacker-controlled. They must not reach `dangerouslySetInnerHTML`, `eval`, URL navigation, or a shell. Markdown and ANSI rendering stay sanitized.
- Secrets: tokens and keys go through `keyring` (Credential Manager, Keychain, Secret Service), never into state files, logs, telemetry, crash reports, error messages or fixtures. MCP output passes through `src-tauri/src/mcp/redact.rs`.
- AI and MCP: model output and tool arguments are untrusted. Actions that change state go through the confirmation flow in `src-tauri/src/mcp/confirm.rs` and the approval card. Look for prompt injection paths from container data into tool calls.
- Network: HTTPS by default, certificate checks on, timeouts set. Localhost listeners bind to `127.0.0.1` and authenticate.
- Dependencies: a new crate or npm package needs a reason. Check its maintenance, license and install scripts. Lockfiles change only with the manifest.
- Workflows: see `workflows.instructions.md`. Flag `${{ }}` expressions from pull request data inside `run:`.

When in doubt, mark it `blocking` and ask.

## Accessibility and responsive layout

Apply `frontend.instructions.md` to any change under `src/`, `demo/` or `website/src/`. Ask for `pnpm a11y:demo` output when the pull request changes UI and doesn't mention it.

## Prose

Apply `prose.instructions.md` to Markdown, UI strings and the pull request body. Quote the offending phrase and give a plainer rewrite.

## Pull request body

- The before-and-after screenshots table is filled in, or says `N/A: no visible change` with a reason that holds up against the diff. A diff that touches `src/`, `website/` or `public/` and says N/A is `blocking` unless the reason explains why nothing renders differently.
- UI screenshots cover light and dark and the 960x640 minimum window.
- The checklist boxes match the diff: tests, fixtures, docs and a fragment in `changes/`. A change to a released section of `CHANGELOG.md` needs a reason, and CI's `changelog` job fails on it.
