---
applyTo: "**/*.md,website/**,src/**/*.tsx,src/**/*.ts"
---

# Prose

Every sentence a person reads follows [`.github/skills/writing-whip/SKILL.md`](../skills/writing-whip/SKILL.md), adapted from [tropes.fyi](https://tropes.fyi). That covers the docs site (`website/content/`, `website/src/`), `docs/`, `README.md`, `CHANGELOG.md` and the fragments in `changes/`, pull request bodies, review comments, and UI strings in `src/`. Code comments and commit messages are out of scope.

Read the whole skill before writing. The tropes that show up most often here:

- Negative parallelism ("it's not X, it's Y", "X doesn't just Y, it Z").
- Em dashes. Use a comma, a colon, parentheses or a new sentence.
- Counting before a list ("three reasons", "two things").
- Groups of three, used as rhythm instead of because there are three things.
- Magic adverbs: quietly, deeply, fundamentally, remarkably, seamlessly.
- Banned words: delve, leverage (as a verb), robust, streamline, harness, utilize, landscape, ecosystem, paradigm, tapestry.
- Filler transitions: "It's worth noting", "Importantly", "Interestingly".
- Headings built on what, why or how, and Title Case Headings. Use sentence case.
- Bold at the start of every bullet.
- Unicode arrows and smart quotes. Type `->` and straight quotes.
- Promotional copy. Describe what it does.
- Closing recaps, "In summary", and lines written to be quoted.

Rules specific to Quayside:

- UI copy is short and plain. It says what happened or what to do, and never blames the user (DESIGN.md, quality bar item 5).
- Pick one noun per thing and keep it. A container stays a container.
- Name the source of a claim or drop the claim.
- The product is "Aspire", never ".NET Aspire".
- Changelog entries say what changed for the user, not how it was built.

`pnpm site:build` runs `website/scripts/lint-prose.mjs`, which fails on the mechanical tropes (its `words` and `phrases` lists are the full banned set) in `website/content/docs/` and `website/content/blog/`. Everything else is checked in review.
