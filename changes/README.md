# Changelog fragments

A change that people using Quayside would notice gets a file of its own here instead of a line in [CHANGELOG.md](../CHANGELOG.md), so changes that land together don't edit the same lines. When a release is cut, `node scripts/changelog.mjs release <version>` moves every fragment, and anything still under `## [Unreleased]`, into that version's section and deletes the files. [docs/releasing.md](../docs/releasing.md#changelog-fragments) has the details.

Name the file after the change, in kebab-case, such as `logs-keep-their-place.md`:

```md
---
section: Other fixes
---

- A followed log keeps its place when new lines arrive ([#123](https://github.com/IEvangelist/quayside/issues/123)).
```

- `section` is the `###` heading the notes go under: `Other fixes`, `Other changes`, or a theme of the release such as `Kubernetes`. Fragments that name the same section share one heading, and themes come before `Other changes` and `Other fixes`.
- The notes are bullets, and for a theme an opening sentence, written for people using the app as [docs/releasing.md](../docs/releasing.md#write-the-release-notes) describes. They have no headings of their own.

`node scripts/changelog.mjs preview` prints the next release's notes as they stand, and the website's release notes show them under "Coming in the next release". CI's `changelog` job fails on a fragment the release couldn't merge.
