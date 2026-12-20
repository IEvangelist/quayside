# Releasing Quayside

Releases are built by [`.github/workflows/release.yml`](../.github/workflows/release.yml) when a version tag is pushed. Each one produces Windows installers (NSIS `.exe` and `.msi`, x64 and ARM64) and a signed `latest.json` that the app's updater reads.

## Cut a release

1. Rename the `## [Unreleased]` section of [`CHANGELOG.md`](../CHANGELOG.md) to `## [x.y.z] - yyyy-mm-dd` (or add one). Changes land under Unreleased as they're merged. It becomes the GitHub release notes and the "What's new" text in the update dialog, so write it for people using the app.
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

The workflow checks that the tag matches the app version and that the changelog has a section for it, runs the tests, builds both architectures, smoke-tests the x64 build, and publishes the release.

## Smoke test

Release builds have failed in ways debug builds don't, such as the CSP blocking styles. So before publishing, the workflow starts the x64 build on the Windows runner and runs [`e2e/smoke.mjs`](../e2e/smoke.mjs). It connects to the app's WebView2 over the DevTools protocol, waits for first paint, visits every route declared in `src/App.tsx`, and fails on a "hit a problem" screen, an uncaught error, or any console error, CSP violations included. The workflow hides the runner's Docker, which runs Windows containers, so the app finds no engine: after checking the Welcome page, the script stands in an engine for the UI and every page renders against the real backend. If the smoke test fails, the release stays a draft: delete the draft and the tag, fix the problem, and tag again.

To run it locally, build with an identifier of its own. The single-instance plugin keys on the identifier, so a build with Quayside's would hand off to an installed copy and exit:

```powershell
'{"identifier":"dev.quayside.smoke"}' | Set-Content smoke.json
npx tauri build --no-bundle --config smoke.json
npm run smoke -- --exe src-tauri/target/release/quayside.exe --identifier dev.quayside.smoke
```

The script refuses to start when another copy with that identifier is running, uses a fresh WebView2 profile next to the exe, and closes the app when it's done. Settings for that identifier stay in `%APPDATA%\dev.quayside.smoke`. Pass `--stub-engine` to stand in an engine even when one is ready; it picks one that isn't when it can, so engine calls fail the way they do on the runner. Pass `--port` if 9556 is taken.

## Channels

- **Stable** reads `releases/latest/download/latest.json`. GitHub's "latest" skips prereleases, so a tag like `v0.2.0` reaches Stable.
- **Preview** reads the `channel-preview` release, which the workflow points at every new build, stable or not. Tag a preview as `v0.3.0-preview.1`; it's published as a prerelease and only Preview users get it.

## Signing

- **Update signatures (required).** The updater only installs builds signed with Quayside's key. The public key is in `src-tauri/tauri.conf.json`. The private key is at `%USERPROFILE%\.quayside\updater.key` on the machine that created it, and in the repository secret `TAURI_SIGNING_PRIVATE_KEY`. It has no password, so `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` stays unset. Back the key up somewhere safe: if it's lost, existing installs can never update again.
- **Code signing (not yet).** Installers aren't Authenticode-signed, so a browser download shows a SmartScreen prompt on first run. Updates never do, because Quayside downloads them itself. The plan is SignPath Foundation's free signing for open source. When that's set up, sign the app and installer first, then compute the update signature over the signed installer so updates keep verifying.

## Testing an update locally

Point a release build at a local manifest with `QUAYSIDE_UPDATE_ENDPOINT`. Plain HTTP also needs the test build to allow it:

```powershell
'{"plugins":{"updater":{"dangerousInsecureTransportProtocol":true}}}' | Set-Content insecure.json
$env:TAURI_SIGNING_PRIVATE_KEY = Get-Content -Raw $env:USERPROFILE\.quayside\updater.key
npx tauri build --bundles nsis --config insecure.json
```

Build and install the old version, then build the new one and write a `latest.json` next to its setup file:

```json
{ "version": "0.1.1", "notes": "…", "pub_date": "2026-12-18T00:00:00Z",
  "platforms": { "windows-x86_64": { "signature": "<contents of the .sig file>", "url": "http://127.0.0.1:8787/Quayside_0.1.1_x64-setup.exe" } } }
```

Serve that folder, then start the installed app with `QUAYSIDE_UPDATE_ENDPOINT=http://127.0.0.1:8787/latest.json`. Don't ship a build made with `insecure.json`. Signatures are checked either way; only the transport changes.
