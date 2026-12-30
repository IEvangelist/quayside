## What changed

<!-- What this does and why. Link the issue: "Fixes #123". -->

## Screenshots

<!--
Required on every pull request. Drag images into the cells.
UI changes: show light and dark, and the 960x640 minimum window. Docs site changes: add a phone width.
Nothing visible changed? Replace the table with "N/A: no visible change" and one line saying why.
-->

| Before | After |
|---|---|
|  |  |

## Checklist

- [ ] Tests cover the new behavior (`pnpm test`, `cargo test`, clippy clean). A bug fix has a regression test.
- [ ] Every new or changed persisted type (a state file in Quayside's data folder or a `localStorage` key) has a fixture of the shape it shipped with, under `src-tauri/tests/fixtures/<version>/` or `src/test/fixtures/<version>/`, and a test that loads it.
- [ ] UI changes pass `pnpm a11y:demo` and work by keyboard, in forced colors, at 200% text, and at the 960x640 minimum window.
- [ ] No new shell strings, unchecked paths, secrets in logs or state, or widened Tauri permissions. New dependencies are explained above.
- [ ] The docs are updated, and a fragment in `changes/` describes anything you can see ([changes/README.md](../changes/README.md)), following `.github/instructions/prose.instructions.md`. `CHANGELOG.md` itself is left as it is.
