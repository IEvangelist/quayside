# Strategic backlog in the repository

Backlog id `w0-backlog-doc`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | Nothing |

- `docs/backlog.md`: a "Strategic backlog" section at the top with a table of every todo (id, feature, wave, flag, status) linking to `docs/specs/<id>.md`, and a note on where the list came from (the competitive analysis).
- `docs/specs/README.md`: definition of done, UX patterns, flags, performance defaults, testing layers, docs and screenshot rules, from this plan and rewritten to the prose rules.
- `docs/specs/<id>.md` for every feature below: why (evidence from the report, with links), UX, backend, frontend, engines, agents and CLI, tests, performance, docs and risks.
- `PRODUCT.md`: team policy, managed settings and the extension API move from out of scope or undecided to planned, pointing at the backlog.
- Check: prose rules by hand; `pnpm site:build` is unaffected.
