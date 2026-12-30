# The final docs pass

Backlog id `w5-docs-polish`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [w5-vpat](w5-vpat.md) and every wave 4 todo |
| Touches | docs, README |

- README sections for the new headline features, with `pnpm site:shots --readme`; the introduction and the landing page's features; a review of the compatibility matrix; `docs/performance.md` measured again with `e2e/perf.mjs`, flags on and off; DESIGN.md checked for every new pattern. Optionally, a "What's new" blog post.

What it became:

- No blog post: 0.12.0 had one, and the release after it is a patch.
- `docs/performance.md` is measured on GitHub's Windows runner by `.github/workflows/app-perf.yml`, a manual workflow, because a PC with Quayside installed hands a second copy to the one already open. The runner's Docker runs Windows containers, so a Compose app of Nano Server containers (`e2e/perf-app`) stands in for the Linux app.
- Flows: `docs-links-*` in `e2e/flows/w5-docs-polish.mjs` open every link in `website/src/app-links.mjs` in the demo, through the same event and `link_take` the backend uses, and the `readme-*` flows hold the states the README's screenshots come from to what the README says about them.
