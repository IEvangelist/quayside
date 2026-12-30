# Real pull counts in the extension Marketplace

Backlog id `marketplace-pulls`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | None |
| Touches | `src-tauri/src/extensions/mod.rs` (`extensions_catalog`), `src-tauri/src/hub.rs`, `src/pages/Extensions.tsx`, `src/lib/extensions.ts`, demo fixtures for extensions |

Why: the Marketplace's counts come from Docker Hub's catalog search, which gives each extension's pulls as a rounded string such as "10K+" or "1M+". Quayside reads that as 10,000 or 1,000,000, so every count is a round number that looks invented, and extensions in the same bucket tie.

## Exact counts

- Each extension's exact `pull_count` comes from Docker Hub's repository API (`/v2/repositories/<namespace>/<name>/`). Quayside reads them in the background after the catalog loads, a few at a time, within Docker Hub's rate limits, and keeps them on disk for a day, so opening the Marketplace again reads none.
- Until an exact count arrives, the card shows the catalog's figure as it is ("10K+ pulls"), never a made-up exact number. A count that can't be read says nothing rather than a guess.
- The card shows the count in the current language's compact form ("12.4K pulls"), with the exact number in a tooltip and in the accessible name. The word is "pulls", which is what Docker Hub counts.
- Most Pulled orders by exact counts once they're in. The order doesn't jump under the pointer: cards reorder only when the list is next opened or sorted.
- The demo's fixtures use counts shaped like real ones.

## Checks and docs

- Rust tests: reading `pull_count` from a repository answer; a failed or rate-limited read keeps the catalog's figure; the cache's expiry; the concurrency limit.
- A live test that reads one real extension's exact count from Docker Hub.
- DOM tests: a rounded figure, then the exact one, with the tooltip and the accessible name; a flow `e2e/flows/marketplace-pulls.mjs` over the demo's Marketplace in every audit mode.
- Performance: the Marketplace's first paint doesn't wait for exact counts; at most a few requests run at once.
- The Extensions docs page says where the counts come from. Screenshots of the Marketplace in light and dark.
- One CHANGELOG entry under `## [Unreleased]`.

## As built

- `extensions_pull_counts` (`src-tauri/src/extensions/pulls.rs`) takes the repositories the window lacks counts for, answers the ones read in the last day from `extension-pulls.json` in the data folder, and reads the rest four at a time, streaming them in 100 ms batches. `extensions_catalog` fills in the counts read in the last day, so a second visit shows them at first paint and asks nothing.
- Docker Hub allows each address 180 requests a minute (`x-ratelimit-*` headers). Quayside stops starting requests once 30 or fewer are left, or on a 429, and keeps the time Docker Hub gives (`Retry-After`, else the window's reset, at most 15 minutes) in the same file. A 404 is kept as "no count" for a day; errors and timeouts aren't kept, and eight failures in a row end the read.
- The Marketplace has a **Most Pulled** and **Name** sort. Cards keep their places while counts arrive; **Sort Again** appears once the counts that arrived would order them differently.
- Demo scenarios: `marketplace-pulls-first-visit`, `marketplace-pulls-limited` and `marketplace-pulls-unreachable`; without one, the demo is a visit within a day of the last. The live test is `extensions::pulls::live::docker_hub_gives_an_extensions_exact_pull_count`, which `live.yml`'s Docker job runs.
