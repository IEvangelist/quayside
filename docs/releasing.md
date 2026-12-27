# Releasing Quayside

Releases are built by [`.github/workflows/release.yml`](../.github/workflows/release.yml) when a version tag is pushed. Each one produces Windows installers (NSIS `.exe` and `.msi`, x64 and ARM64), preview builds for macOS (a `.dmg` each for Apple silicon and Intel) and Linux (`.AppImage`, `.deb` and `.rpm`, x64 and Arm64), a signed `latest.json` that the app's updater reads, and a CycloneDX SBOM per Windows architecture.

## Cut a release

The full checklist, in order, is [.github/skills/release/SKILL.md](../.github/skills/release/SKILL.md): checking CI on main, accounting for new contributors, the changelog, the version, a blog post, tagging and confirming the website updated. AI agents load it as a skill. The short version:

1. Rename the `## [Unreleased]` section of [`CHANGELOG.md`](../CHANGELOG.md) to `## [x.y.z] - yyyy-mm-dd` (or add one). Changes land under Unreleased as they're merged. It becomes the GitHub release notes, the "What's new" text in the update dialog and a section of the website's release notes, so write it for people using the app, in the shape below. Preview what the release will get with `node scripts/release-notes.mjs x.y.z` once the tag exists locally.
2. Set the version everywhere it's written:
   ```powershell
   node scripts/version.mjs 0.2.0
   ```
3. Commit, tag and push:
   ```powershell
   git commit -am "Release 0.2.0"
   git tag v0.2.0
   git push origin main v0.2.0
   ```

The workflow checks that the tag matches the app version and that the changelog has a section for it, runs the tests, builds every platform, attaches the SBOMs, and publishes the release. The release build is smoke-tested earlier, in CI, so tag a commit whose CI passed (see [Smoke test](#smoke-test)). Submitting it to WinGet is a separate, manual workflow (see [WinGet](#winget)).

## Write the release notes

Each release's section reads as a short story of the release:

1. A lead paragraph of two or three sentences: what the release is about and who it's for. Skip it only for a one-line fix release.
2. Themes as `###` headings, in sentence case, biggest first (like "Kubernetes apps beside your Compose apps" or "Accessibility"). Each theme opens with a sentence when it needs one, then bullets for the specifics. End with "Other fixes" for what doesn't fit a theme. The website's share card shows the first four theme headings, so make them read well on their own.
3. Links to the work. End a theme's opening sentence or a bullet with its issue and commits, as full links so they work in the app and on the website too (a bare `#12` only links on GitHub): `([#9](https://github.com/IEvangelist/quayside/issues/9), [982064e](https://github.com/IEvangelist/quayside/commit/982064e))`. Link a pull request instead of the commits when the change came in through one. `git log --format="%h %s%n%b" v0.2.1..HEAD` lists the commits with their `Fixes #` lines.

Write plain sentences with straight ASCII punctuation; bold only the names of buttons and commands, never the start of every bullet. The website's prose rules in [`.github/skills/writing-whip/SKILL.md`](../.github/skills/writing-whip/SKILL.md) apply.

Don't write a compare link, a contributor list or the pull requests: [`scripts/release-notes.mjs`](../scripts/release-notes.mjs), run by the workflow's `check` job, appends them below the section. It compares a Stable release with the previous Stable one (so the link covers every preview in between) and a preview with the tag before it, takes the contributors from GitHub's compare API (bots left out), marks first contributions (logins with no commit before the previous release) and the pull requests from commit subjects ending in `(#n)`. The website adds its own compare link next to each release.

## Smoke test

Release builds have failed in ways debug builds and unit tests don't: the CSP blocked styles once, and 0.8.1 overflowed its main thread's stack whenever the page reloaded. So CI's `smoke` job builds the release profile on the Windows runner, for every pull request that touches the app and every push to main, and runs [`e2e/smoke.mjs`](../e2e/smoke.mjs) against it. `CI passed` needs it, so a build that fails it can't merge or be tagged.

The script connects to the app's WebView2 over the DevTools protocol, reloads the page so it sees it from the first byte, waits for first paint and visits every route declared in `src/App.tsx`. It fails if Quayside exits, a page shows the "hit a problem" screen or doesn't render, or there's an uncaught error or a CSP violation. Other console errors are listed as warnings in the job summary. When Quayside exits, the failure gives its exit code (`0xC00000FD` is a stack overflow) and what it wrote to stderr. The job hides the runner's Docker, which runs Windows containers, so the app finds no engine: after checking the Welcome page, the script stands in an engine for the UI and every page renders against the real backend.

To run it locally, build with an identifier of its own. The single-instance plugin keys on the identifier, so a build with Quayside's would hand off to an installed copy and exit:

```powershell
'{"identifier":"dev.quayside.smoke"}' | Set-Content smoke.json
pnpm tauri build --no-bundle --config smoke.json
pnpm smoke --exe src-tauri/target/release/quayside.exe --identifier dev.quayside.smoke
```

The script refuses to start when another copy with that identifier is running, uses a fresh WebView2 profile next to the exe, and closes the app when it's done. Settings for that identifier stay in `%APPDATA%\dev.quayside.smoke`. Pass `--stub-engine` to stand in an engine even when one is ready; it picks one that isn't when it can, so engine calls fail the way they do on the runner. Pass `--port` if 9556 is taken.

The script asks for the debugging port two ways: `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS`, and `QUAYSIDE_REMOTE_DEBUGGING_PORT`, which Quayside passes to WebView2 itself when it creates its window. The GitHub runner's WebView2 ignores the first once an app passes arguments of its own, which Quayside (through Wry) always does.

## macOS and Linux

Each runs in its own build job: `aarch64-apple-darwin` and `x86_64-apple-darwin` side by side on `macos-latest` (two builds in parallel finish far sooner than one universal build, which compiles both in a row), and `x86_64-unknown-linux-gnu` on `ubuntu-22.04` and `aarch64-unknown-linux-gnu` on `ubuntu-22.04-arm` (the oldest supported Ubuntu, so the AppImage and packages work with older glibc; the Arm runner builds natively, with no cross-compiling). tauri-action adds their entries (`darwin-aarch64`, `darwin-x86_64`, `linux-x86_64`, `linux-aarch64`) to `latest.json`, signed with the same updater key. Macs that installed a universal build update to the build for their own architecture. The smoke test and the SBOMs stay Windows only. Platform settings come from `src-tauri/tauri.macos.conf.json` and `src-tauri/tauri.linux.conf.json`, which Tauri merges over `tauri.conf.json`.

The DMG isn't signed or notarized yet, so Gatekeeper blocks it until the user opens it from the context menu. Signing it needs an Apple Developer Program membership (99 USD a year) and these repository secrets, which tauri-action passes to the bundler:

- `APPLE_CERTIFICATE` (a base64 Developer ID Application `.p12`), `APPLE_CERTIFICATE_PASSWORD` and `APPLE_SIGNING_IDENTITY`.
- `APPLE_ID`, `APPLE_PASSWORD` (an app-specific password) and `APPLE_TEAM_ID`, for notarization.

Add them to the tauri-action step's `env` for the macOS job only. Linux packages need no signing for the updater; the AppImage updates itself, and the `.deb` and `.rpm` update from a new download.

## Channels

- **Stable** reads `releases/latest/download/latest.json`. GitHub's "latest" skips prereleases, so a tag like `v0.2.0` reaches Stable.
- **Preview** reads the `channel-preview` release, which the workflow points at every new build, stable or not. Tag a preview as `v0.3.0-preview.1`; it's published as a prerelease and only Preview users get it.

## Signing

- **Update signatures (required).** The updater only installs builds signed with Quayside's key. The public key is in `src-tauri/tauri.conf.json`. The private key is at `%USERPROFILE%\.quayside\updater.key` on the machine that created it, and in the repository secret `TAURI_SIGNING_PRIVATE_KEY`. It has no password, so `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` stays unset. Back the key up somewhere safe: if it's lost, existing installs can never update again.
- **Code signing (not yet).** Installers aren't Authenticode-signed, so a browser download shows a SmartScreen prompt on first run. Updates never do, because Quayside downloads them itself.

## SBOM

Each release has a CycloneDX 1.6 SBOM per architecture, `Quayside_<version>_x64.cdx.json` and `Quayside_<version>_arm64.cdx.json`. Each lists the Rust crates compiled into that architecture's build (from `cargo cyclonedx --target <triple> --no-build-deps`, so `[build-dependencies]` are left out) and the npm packages the frontend ships (from `pnpm sbom --prod --lockfile-only`, reading `pnpm-lock.yaml`). The two are merged under a `Quayside` component with `cyclonedx merge`, and the result is validated against the schema before it's attached. The tool versions are pinned in the workflow's `sbom` job, and pnpm's in `package.json`.

To generate one locally, install the same versions of [cargo-cyclonedx](https://github.com/CycloneDX/cyclonedx-rust-cargo/releases) and [cyclonedx-cli](https://github.com/CycloneDX/cyclonedx-cli/releases) and run the job's script from the repository root with Git Bash, setting `VERSION` and `GITHUB_REPOSITORY` first.

## WinGet

Quayside isn't published to WinGet. The tooling below is ready for a first submission, and nothing in the README or the docs should mention `winget install IEvangelist.Quayside` until a winget-pkgs pull request has merged.

The package would be `IEvangelist.Quayside`, install-only. `winget install IEvangelist.Quayside` would put Quayside on a PC, and the app's updater would keep it current from then on. The installer manifest sets `RequireExplicitUpgrade`, so `winget upgrade --all` skips Quayside and never competes with the updater. `winget upgrade IEvangelist.Quayside` still works for someone who asks for it by name.

The manifest lists all four installers, setup.exe first: it's `nullsoft`, installs per user with no admin prompt, and is what the README recommends. The MSI (`wix`, per machine) is there for `winget install IEvangelist.Quayside --scope machine`.

Releases don't go to WinGet on their own. [`.github/workflows/winget.yml`](../.github/workflows/winget.yml) runs by hand and submits the release GitHub marks as Latest, which is never a draft or a prerelease. [`scripts/winget.ps1`](../scripts/winget.ps1) writes the manifests: it downloads the four installers, checks each against the digest GitHub recorded, reads each MSI's ProductCode and UpgradeCode, and checks the result against WinGet's schema. The workflow uploads the manifests as an artifact, skips a version that winget-pkgs already has or has an open pull request for, and otherwise runs `wingetcreate submit`, which forks [microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs) under the token's account and opens the pull request.

### Set up the token

The pull request comes from the account that owns the `WINGET_TOKEN` repository secret:

1. Create a [classic personal access token](https://github.com/settings/tokens/new) with only the `public_repo` scope. wingetcreate doesn't work with fine-grained tokens. microsoft/winget-pkgs belongs to Microsoft's open source enterprise, which, according to [Container Desktop's WinGet workflow](https://github.com/qxsch/ContainerDesktop/blob/main/.github/workflows/winget.yml), rejects classic tokens from its members that live longer than 8 days. Give the token a 7-day expiry and create a new one before each submission.
2. Save it as the repository secret: `gh secret set WINGET_TOKEN --repo IEvangelist/quayside`, then paste the token.

### Submit a release

```powershell
gh workflow run winget.yml                     # dry run: writes and checks the manifests only
gh workflow run winget.yml -f dry_run=false    # submits to winget-pkgs
gh run watch (gh run list --workflow winget.yml --limit 1 --json databaseId --jq '.[0].databaseId') --exit-status
```

The run's log links the pull request in winget-pkgs. The first submission is a new package, so a winget-pkgs moderator reviews it by hand; later versions usually merge once the automated checks pass. Answer review comments on that pull request from the token's account. Microsoft's CLA bot may ask that account to sign the CLA once. The package appears in `winget search quayside` after the pull request merges.

To check the manifests without the workflow, run the script and validate its output on Windows:

```powershell
pwsh -File scripts\winget.ps1 -Output target\winget                  # Latest; pass -Tag vX.Y.Z for another Stable release
winget validate --manifest target\winget\manifests\i\IEvangelist\Quayside\<version>
```

Submitting every Stable release is optional, since installed copies update themselves. Each submission moves `winget install` to that version, so new installs start closer to current.

## Testing an update locally

Point a release build at a local manifest with `QUAYSIDE_UPDATE_ENDPOINT`. Plain HTTP also needs the test build to allow it:

```powershell
'{"plugins":{"updater":{"dangerousInsecureTransportProtocol":true}}}' | Set-Content insecure.json
$env:TAURI_SIGNING_PRIVATE_KEY = Get-Content -Raw $env:USERPROFILE\.quayside\updater.key
pnpm tauri build --bundles nsis --config insecure.json
```

Build and install the old version, then build the new one and write a `latest.json` next to its setup file:

```json
{ "version": "0.1.1", "notes": "…", "pub_date": "2026-12-18T00:00:00Z",
  "platforms": { "windows-x86_64": { "signature": "<contents of the .sig file>", "url": "http://127.0.0.1:8787/Quayside_0.1.1_x64-setup.exe" } } }
```

Serve that folder, then start the installed app with `QUAYSIDE_UPDATE_ENDPOINT=http://127.0.0.1:8787/latest.json`. Don't ship a build made with `insecure.json`. Signatures are checked either way; only the transport changes.

## MCP Registry

[`server.json`](../server.json) lists Quayside's MCP server in the [official MCP Registry](https://registry.modelcontextprotocol.io). The server ships inside the app rather than as an npm, PyPI, NuGet or OCI package, so the listing has no `packages` and points to the MCP server docs through `websiteUrl`, as the registry's schema allows for servers embedded in a desktop app. `scripts/version.mjs` keeps its version in step with the app. After a Stable release, publish it with the registry's [`mcp-publisher`](https://github.com/modelcontextprotocol/registry/releases) from the repository root, signed in to GitHub as IEvangelist (the `io.github.IEvangelist/` namespace needs that account):

```powershell
mcp-publisher validate
mcp-publisher login github
mcp-publisher publish
```
