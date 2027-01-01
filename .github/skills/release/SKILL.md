---
name: release
description: >-
  Cut a Quayside release, start to finish and in order: check CI on main, account for new
  contributors, write the CHANGELOG section, set the version, optionally add a blog post, push
  main, tag, watch the release workflow, confirm the website picked it up and optionally submit
  it to WinGet. Use whenever someone
  asks to release, ship, tag or publish a new version, or to write release notes.
---

# Release Quayside

Follow these steps in order. Each one depends on the one before it. [docs/releasing.md](../../../docs/releasing.md) explains why the pipeline works the way it does; this file is the checklist. Write every piece of prose (changelog, blog post) with [writing-whip](../writing-whip/SKILL.md) loaded.

Commands are PowerShell from the repository root. `$v` is the new version without the `v`, `$prev` the last release.

## 1. Start from a clean, current main

```powershell
git fetch origin --tags
git switch main; git pull --ff-only
git status --short            # must be empty
$prev = (git tag --list "v*" --sort=-v:refname | Select-Object -First 1).TrimStart("v")
git log --oneline "v$prev..HEAD"
```

If nothing user-visible landed since `v$prev`, stop: there's nothing to release.

## 2. Pick the version

- New features or behavior: bump the minor (`0.6.1` -> `0.7.0`).
- Only fixes: bump the patch (`0.6.1` -> `0.6.2`).
- A Preview-only build: `0.7.0-preview.1`. It's published as a prerelease and only the Preview channel gets it.

When it isn't obvious, ask the maintainer.

## 3. Check CI on main

Every workflow on main's HEAD must have finished green before anything is tagged.

```powershell
$head = git rev-parse HEAD
gh run list --commit $head --json name,status,conclusion --jq '.[] | "\(.name): \(.status) \(.conclusion)"'
```

- **CI** (its aggregate job is `CI passed`) and **CodeQL** must be `success`. CI includes the smoke test, which starts the Windows release build and visits every page. Wait for `in_progress` runs with `gh run watch <id> --exit-status`.
- A `cancelled` run doesn't count: a later push cancelled it. Rerun it (`gh run rerun <id>`) or wait for the newer push's run.
- A failure blocks the release. Fix it on main first, and compare against the previous green run before calling it flaky.
- Check open pull requests the maintainer may want in this release: `gh pr list --state open`. Ask before leaving out one that looks ready.

## 4. Account for contributors

```powershell
gh api "repos/IEvangelist/quayside/compare/v$prev...HEAD" --jq '[.commits[].author.login // empty] | unique | .[]'
node website/scripts/contributors.mjs   # refreshes website/contributors.json, the Contributors page's offline snapshot
```

- For each login that isn't a bot, check whether it's a first contribution: `gh api "repos/IEvangelist/quayside/commits?sha=v$prev&author=<login>&per_page=1" --jq length` prints `0` for a first-timer.
- Name first-time contributors in the changelog's lead paragraph or in the bullet for their change, with a link to their profile. The release notes footer lists every contributor and marks first contributions on its own (`scripts/release-notes.mjs`), so don't write a contributor list by hand.
- If a first-timer wrote a blog post, add them to `authors` in `website/src/blog.ts`.
- Commit the refreshed `website/contributors.json` with the release.

## 5. Write the CHANGELOG section

Merge the notes for the release into `CHANGELOG.md`:

```powershell
node scripts/changelog.mjs preview          # what the release will get, without writing it
node scripts/changelog.mjs release $v
```

`release` moves what's under `## [Unreleased]`, and every fragment in `changes/`, into a new `## [$v] - yyyy-mm-dd` section dated today (`--date` sets another), with each fragment under the section its front matter names, and deletes the fragments. Then edit the section into the shape [docs/releasing.md](../../../docs/releasing.md#write-the-release-notes) describes:

1. A lead paragraph of two or three sentences: what the release is about and who it's for.
2. `###` themes in sentence case, biggest first, then `### Other fixes`. The website's share card shows the first four theme headings.
3. A link to the work at the end of each theme sentence or bullet, as full URLs: the pull request when the change came through one, otherwise the issue and commit. `git log --format="%h %s%n%b" "v$prev..HEAD"` lists them with their `Fixes #` lines.

Merge in anything that landed without a fragment. Every user-visible change in `git log "v$prev..HEAD"` should appear. Leave out CI, tests, refactors and docs-only changes unless a user would notice them.

Don't add a compare link, a contributor list or a pull request list. The release workflow appends them. Don't touch the sections of earlier releases: CI's `changelog` job fails when one differs from its tag's copy.

## 6. Set the version

```powershell
node scripts/version.mjs $v
```

This writes `package.json`, `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml`, `server.json` (the MCP Registry listing) and the `quayside` entry in `src-tauri/Cargo.lock`. It needs only Node, not cargo.

## 7. Blog post (minor and major releases)

A release with a theme worth explaining gets a post in `website/content/blog/<slug>.md`. Patch releases don't. Front matter is described in [docs/website.md](../../../docs/website.md#writing-a-blog-post): `title`, `description`, `share`, `date` (the release date), `author` (a key in `website/src/blog.ts`), `tags`, and `cover` (a shot id from `website/shots.json`). Link the post from the changelog's lead paragraph once it's published. Ask the maintainer before writing one, since the post goes out under their name.

## 8. Check the release commit locally

```powershell
npx vitest run scripts/release-notes.test.mjs scripts/changelog.test.mjs
node scripts/changelog.mjs check --release $v   # the section is there, no fragment is left, earlier sections unchanged
pnpm site:build                 # prose lint, changelog and version on the site
```

If the release changes the build, the packaging or a workflow, run the release workflow's dry run from main first (`gh workflow run release.yml --ref main`; [docs/releasing.md](../../../docs/releasing.md#dry-run)) and wait for it to pass.

Preview the notes after the commit in step 9 by tagging locally: `git tag "v$v"; node scripts/release-notes.mjs $v`. Read the section, then the compare link, contributors, first contributions and pull requests. If you change anything, amend the commit and move the local tag (`git tag -f "v$v"`).

## 9. Commit and push main

```powershell
git add -A
git commit -m "Release $v"
git push origin main
```

Wait for **CI** on this commit to finish green (step 3's commands, with the new HEAD). Don't push anything else to main meanwhile.

If main moved since step 1, rebase, recheck what landed, add it to the changelog, and wait for CI again.

## 10. Tag and push the tag

```powershell
git tag -f "v$v"                # on the release commit that passed CI
git push origin "v$v"
$run = gh run list --workflow release.yml --limit 1 --json databaseId --jq '.[0].databaseId'
gh run watch $run --exit-status
```

`release.yml` checks that the tag matches `tauri.conf.json`, that the changelog has the section and that no fragment is left in `changes/`, builds every platform and the Flatpak bundles, attaches the SBOMs and the bundles and publishes. Each build runs `pnpm test` again and tries it once more when it fails; a warning titled **Flaky test** in the run means a test failed once and needs fixing on main. For a Stable release its **Package managers** job then installs and publishes the Homebrew, Scoop and Chocolatey packages; one whose secret isn't set yet is skipped with a notice, which isn't a failure. Its **mcp-registry** job lists the version in the official MCP Registry. A failed listing doesn't fail the run: that job alone shows as failed, with the command that lists it again in its summary. Its **store** job bundles the x64 and Arm64 MSIX packages and submits them to the Microsoft Store; while the Store's secrets aren't set it's skipped with a notice. Never move a tag after the release is published.

Code signing works the same way: a platform whose secrets aren't set is skipped with a notice. When SignPath is set up, the run stops at **sign-windows** until the maintainer approves the signing request in SignPath, so tell them it's waiting ([docs/releasing.md](../../../docs/releasing.md#approve-a-release)). If **check** fails because signing is only partly set up, its error names the missing secret or variable; only the maintainer can set it.

If a build fails, the release stays a draft. Delete the draft and the tag (`gh release delete "v$v" --yes; git push origin ":refs/tags/v$v"`), fix the problem on main, and go back to step 9.

## 11. Confirm it shipped

```powershell
gh release view "v$v" --json isDraft,isPrerelease,url,assets --jq '{url, isDraft, isPrerelease, assets: [.assets[].name]}'
```

- Not a draft. Stable releases aren't prereleases. `latest.json`, the Windows `.exe` and `.msi` for x64 and arm64, both macOS `.dmg` files, Linux `.AppImage`, `.deb` and `.rpm` for both architectures, both `.flatpak` bundles, and both `.cdx.json` SBOMs are attached.
- The run's **check** summary says which installers were signed. For each signed platform, the signature tables in **sign-windows** and in the macOS builds have no failures. The first signed release has its own follow-ups ([docs/releasing.md](../../../docs/releasing.md#the-first-signed-release)).
- The release body ends with the generated footer, and it names any first contributions.
- `release.yml` dispatches the **Website** workflow. Once it finishes, the site shows the new version: `(Invoke-WebRequest https://ievangelist.github.io/quayside/).Content -match [regex]::Escape($v)`.
- `/docs/release-notes` on the site has the new section, and the blog post (if any) is live.
- For a Stable release, the **mcp-registry / Publish** job's summary says `Listed:` and this prints `$v`: `(Invoke-RestMethod "https://registry.modelcontextprotocol.io/v0.1/servers/io.github.IEvangelist%2Fquayside/versions/latest").server.version`. If the summary says **Not listed**, fix the failed step ([docs/releasing.md](../../../docs/releasing.md#mcp-registry)) and run the command it gives.
- The **install-checks** jobs pass: each installer was installed, upgraded from the release before, started and removed on a clean runner ([docs/releasing.md](../../../docs/releasing.md#install-checks)). A failure there doesn't touch the published release. Read the failed job's summary and its `install-check-<kind>` artifact, fix the problem on main and ship a patch release.
- For a Stable release, the **store** job's summary says **Submitted**. The Store certifies it and publishes it on its own, usually within a day; `msstore submission status 9NGZ6NBPP5SG` says where it is. If the job was skipped or failed, tell the maintainer to upload the run's `msixbundle` artifact in Partner Center ([docs/releasing.md](../../../docs/releasing.md#microsoft-store)).

## 12. Submit to WinGet (Stable releases, ask first)

Ask the maintainer whether this release goes to WinGet. The listing is install-only, so skipping a release only means new installs start on an older version. If yes, the `WINGET_TOKEN` secret needs a token from the last 7 days ([docs/releasing.md](../../../docs/releasing.md#winget)); only the maintainer can create it.

```powershell
gh workflow run winget.yml                     # dry run first
gh run watch (gh run list --workflow winget.yml --limit 1 --json databaseId --jq '.[0].databaseId') --exit-status
gh workflow run winget.yml -f dry_run=false
gh run watch (gh run list --workflow winget.yml --limit 1 --json databaseId --jq '.[0].databaseId') --exit-status
```

The run submits the release marked Latest, so wait until step 11 shows this release as Latest. Its log links the winget-pkgs pull request. Never run it for a Preview.

## 13. Report back

Give the maintainer the release URL, the version, first-time contributors by name, the winget-pkgs pull request if there is one, and anything that needs a person: a draft left behind, a failed check, a version the MCP Registry didn't list, a Store submission that was skipped or failed, or an announcement to post.
