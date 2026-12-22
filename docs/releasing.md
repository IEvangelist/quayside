# Releasing Quayside

Releases are built by [`.github/workflows/release.yml`](../.github/workflows/release.yml) when a version tag is pushed. Each one produces Windows installers (NSIS `.exe` and `.msi`, x64 and ARM64), preview builds for macOS (a `.dmg` each for Apple silicon and Intel) and Linux (`.AppImage`, `.deb` and `.rpm`, x64 and Arm64), a signed `latest.json` that the app's updater reads, and a CycloneDX SBOM per Windows architecture. Stable releases then go to WinGet.

## Cut a release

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

The workflow checks that the tag matches the app version and that the changelog has a section for it, runs the tests, builds both architectures, smoke-tests the x64 build, attaches the SBOMs, and publishes the release. For a Stable release it then submits the new version to WinGet.

## Write the release notes

Each release's section reads as a short story of the release:

1. A lead paragraph of two or three sentences: what the release is about and who it's for. Skip it only for a one-line fix release.
2. Themes as `###` headings, in sentence case, biggest first (like "Kubernetes apps beside your Compose apps" or "Accessibility"). Each theme opens with a sentence when it needs one, then bullets for the specifics. End with "Other fixes" for what doesn't fit a theme. The website's share card shows the first four theme headings, so make them read well on their own.
3. Links to the work. End a theme's opening sentence or a bullet with its issue and commits, as full links so they work in the app and on the website too (a bare `#12` only links on GitHub): `([#9](https://github.com/IEvangelist/quayside/issues/9), [982064e](https://github.com/IEvangelist/quayside/commit/982064e))`. Link a pull request instead of the commits when the change came in through one. `git log --format="%h %s%n%b" v0.2.1..HEAD` lists the commits with their `Fixes #` lines.

Write plain sentences with straight ASCII punctuation; bold only the names of buttons and commands, never the start of every bullet. The website's prose rules in [`.github/skills/writing-whip/SKILL.md`](../.github/skills/writing-whip/SKILL.md) apply.

Don't write a compare link, a contributor list or the pull requests: [`scripts/release-notes.mjs`](../scripts/release-notes.mjs), run by the workflow's `check` job, appends them below the section. It compares a Stable release with the previous Stable one (so the link covers every preview in between) and a preview with the tag before it, takes the contributors from GitHub's compare API (bots left out) and the pull requests from commit subjects ending in `(#n)`. The website adds its own compare link next to each release.

## Smoke test

Release builds have failed in ways debug builds don't, such as the CSP blocking styles. So before publishing, the workflow starts the x64 build on the Windows runner and runs [`e2e/smoke.mjs`](../e2e/smoke.mjs). It connects to the app's WebView2 over the DevTools protocol, waits for first paint, visits every route declared in `src/App.tsx`, and fails on a "hit a problem" screen, an uncaught error, or any console error, CSP violations included. The workflow hides the runner's Docker, which runs Windows containers, so the app finds no engine: after checking the Welcome page, the script stands in an engine for the UI and every page renders against the real backend. If the smoke test fails, the release stays a draft: delete the draft and the tag, fix the problem, and tag again.

To run it locally, build with an identifier of its own. The single-instance plugin keys on the identifier, so a build with Quayside's would hand off to an installed copy and exit:

```powershell
'{"identifier":"dev.quayside.smoke"}' | Set-Content smoke.json
pnpm tauri build --no-bundle --config smoke.json
pnpm smoke --exe src-tauri/target/release/quayside.exe --identifier dev.quayside.smoke
```

The script refuses to start when another copy with that identifier is running, uses a fresh WebView2 profile next to the exe, and closes the app when it's done. Settings for that identifier stay in `%APPDATA%\dev.quayside.smoke`. Pass `--stub-engine` to stand in an engine even when one is ready; it picks one that isn't when it can, so engine calls fail the way they do on the runner. Pass `--port` if 9556 is taken.

The script asks for the debugging port two ways: `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS`, and `QUAYSIDE_REMOTE_DEBUGGING_PORT`, which Quayside passes to WebView2 itself when it creates its window. The GitHub runner's WebView2 ignores the first once an app passes arguments of its own, which Quayside (through Wry) always does.

## macOS and Linux

Each runs in its own build job: `aarch64-apple-darwin` and `x86_64-apple-darwin` side by side on `macos-latest` (two builds in parallel finish far sooner than one universal build, which compiles both in a row), and `x86_64-unknown-linux-gnu` on `ubuntu-22.04` and `aarch64-unknown-linux-gnu` on `ubuntu-22.04-arm` (the oldest supported Ubuntu, so the AppImage and packages work with older glibc; the Arm runner builds natively, with no cross-compiling). tauri-action adds their entries (`darwin-aarch64`, `darwin-x86_64`, `linux-x86_64`, `linux-aarch64`) to `latest.json`, signed with the same updater key. Macs that installed a universal build update to the build for their own architecture. The smoke test, SignPath and the SBOMs stay Windows only. Platform settings come from `src-tauri/tauri.macos.conf.json` and `src-tauri/tauri.linux.conf.json`, which Tauri merges over `tauri.conf.json`.

The DMG isn't signed or notarized yet, so Gatekeeper blocks it until the user opens it from the context menu. Signing it needs an Apple Developer Program membership (99 USD a year) and these repository secrets, which tauri-action passes to the bundler:

- `APPLE_CERTIFICATE` (a base64 Developer ID Application `.p12`), `APPLE_CERTIFICATE_PASSWORD` and `APPLE_SIGNING_IDENTITY`.
- `APPLE_ID`, `APPLE_PASSWORD` (an app-specific password) and `APPLE_TEAM_ID`, for notarization.

Add them to the tauri-action step's `env` for the macOS job only. Linux packages need no signing for the updater; the AppImage updates itself, and the `.deb` and `.rpm` update from a new download.

## Channels

- **Stable** reads `releases/latest/download/latest.json`. GitHub's "latest" skips prereleases, so a tag like `v0.2.0` reaches Stable.
- **Preview** reads the `channel-preview` release, which the workflow points at every new build, stable or not. Tag a preview as `v0.3.0-preview.1`; it's published as a prerelease and only Preview users get it.

## Signing

- **Update signatures (required).** The updater only installs builds signed with Quayside's key. The public key is in `src-tauri/tauri.conf.json`. The private key is at `%USERPROFILE%\.quayside\updater.key` on the machine that created it, and in the repository secret `TAURI_SIGNING_PRIVATE_KEY`. It has no password, so `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` stays unset. Back the key up somewhere safe: if it's lost, existing installs can never update again.
- **Code signing (not yet).** Installers aren't Authenticode-signed, so a browser download shows a SmartScreen prompt on first run. Updates never do, because Quayside downloads them itself. The workflow is ready to sign through the [SignPath Foundation](https://signpath.org/), free for open source, once the project is approved. See [Code signing](#code-signing).

## Code signing

The signing steps in `release.yml` only run when the repository variable `SIGNPATH_ENABLED` is `true`. Until then, releases build exactly as before.

### Order of signatures

An update signature (`.sig`, and the copy in `latest.json`) covers the installer's exact bytes, so Authenticode signing has to come first or every update would fail to verify. tauri-action builds the installers, signs them for the updater and uploads it all to the draft in one step. Tauri's hook for signing during the build (`bundle.windows.signCommand`) can't be used: SignPath Foundation requires origin verification, which only works when SignPath's GitHub action submits a workflow artifact. So with signing on, the release goes:

1. **build** (each architecture): after tauri-action and the smoke test, upload the setup.exe and `.msi` as a workflow artifact, submit them to SignPath and wait for the signed files, check each has a valid Authenticode signature, then sign them again for the updater with `tauri signer sign --app-version`.
2. **publish**: replace the draft's installers and `.sig` files with the signed ones, rewrite `latest.json` with the new signatures and asset URLs (replacing an asset changes its ID, and the manifest links assets by ID), and only then publish.

The release is a draft until that last step, so the unsigned files are never public. If signing fails, the release stays a draft: delete it and the tag, fix the problem, and tag again.

### Turn it on

1. **Prepare the repository.** SignPath Foundation's [conditions](https://signpath.org/terms) ask for a "Code signing policy" section on the project's home page and on the download page, naming the team's roles and stating a privacy policy. Add one to the README and the website, for example:
   > **Code signing policy.** Free code signing provided by [SignPath.io](https://about.signpath.io), certificate by [SignPath Foundation](https://signpath.org). Committers, reviewers and approvers: [David Pine](https://github.com/IEvangelist). Privacy: Quayside checks GitHub for updates; otherwise it doesn't send information to other networked systems unless you ask it to.

   Check the privacy line against what the app does at the time. Turn on multi-factor authentication for every GitHub and SignPath account on the team.
2. **Apply** at [signpath.org/apply](https://signpath.org/apply) with the repository URL. Once approved, SignPath creates an organization for the project.
3. **In SignPath**, with the organization they set up:
   - Add the predefined trusted build system **GitHub.com** to the organization and link it to the project, and install the SignPath GitHub app on the repository.
   - Create the project (slug, for example, `quayside`) and a signing policy for releases (slug `release-signing`), with the Foundation certificate and manual approval.
   - Set the project's default artifact configuration to the one below. The build uploads the files from `src-tauri/target/<target>/release/bundle/`, so the zip has an `nsis` and an `msi` folder. The file metadata restrictions (product name and version) are a Foundation requirement:
     ```xml
     <?xml version="1.0" encoding="utf-8"?>
     <artifact-configuration xmlns="http://signpath.io/artifact-configuration/v1">
       <parameters>
         <parameter name="version" required="true" />
       </parameters>
       <zip-file>
         <directory path="nsis">
           <pe-file path="Quayside_${version}_*-setup.exe" product-name="Quayside" product-version="${version}">
             <authenticode-sign />
           </pe-file>
         </directory>
         <directory path="msi">
           <msi-file path="Quayside_${version}_*_en-US.msi" product-name="Quayside" product-version="${version}">
             <pe-file path="**/quayside.exe" product-name="Quayside" product-version="${version}">
               <authenticode-sign />
             </pe-file>
             <authenticode-sign />
           </msi-file>
         </directory>
       </zip-file>
     </artifact-configuration>
     ```
     The workflow passes `version` with each request. Test the configuration in SignPath with a release's installers before the first signed release, and adjust the path of `quayside.exe` inside the MSI if SignPath lists it differently.
   - Create a CI user (or API token) that can submit signing requests to the project.
4. **In GitHub**, under Settings › Secrets and variables › Actions:

   | Kind | Name | Value |
   | --- | --- | --- |
   | Secret | `SIGNPATH_API_TOKEN` | The CI user's API token. |
   | Variable | `SIGNPATH_ORGANIZATION_ID` | The organization's ID, from SignPath's organization settings. |
   | Variable | `SIGNPATH_PROJECT_SLUG` | The project slug, such as `quayside`. |
   | Variable | `SIGNPATH_SIGNING_POLICY_SLUG` | The signing policy slug, such as `release-signing`. |
   | Variable | `SIGNPATH_ENABLED` | `true` |

5. **Release as usual.** Each architecture submits one signing request. Approve both in SignPath; each build waits up to an hour for its approval.
6. **Update the README.** Drop the SmartScreen note from the install section once a signed release is out.

### Limits

- The app inside the MSI is signed (deep signing), but the copy inside setup.exe isn't: SignPath can't open an NSIS installer. SmartScreen looks at the downloaded installer, which is signed. If SignPath starts requiring signed contents, or Smart App Control blocks the unsigned app, sign `quayside.exe` before NSIS packs it. Tauri writes the installer type into the binary for each installer, so the build would become `tauri build --no-bundle`, then for each type a patched, signed copy of `quayside.exe` and `tauri bundle --bundles <type> --no-binary-patching`, then the installer signing and updater signing above, with the workflow uploading the files and writing `latest.json` instead of tauri-action.
- The NSIS uninstaller (`uninstall.exe`) stays unsigned for the same reason.

## SBOM

Each release has a CycloneDX 1.6 SBOM per architecture, `Quayside_<version>_x64.cdx.json` and `Quayside_<version>_arm64.cdx.json`. Each lists the Rust crates compiled into that architecture's build (from `cargo cyclonedx --target <triple> --no-build-deps`, so `[build-dependencies]` are left out) and the npm packages the frontend ships (from `pnpm sbom --prod --lockfile-only`, reading `pnpm-lock.yaml`). The two are merged under a `Quayside` component with `cyclonedx merge`, and the result is validated against the schema before it's attached. The tool versions are pinned in the workflow's `sbom` job, and pnpm's in `package.json`.

To generate one locally, install the same versions of [cargo-cyclonedx](https://github.com/CycloneDX/cyclonedx-rust-cargo/releases) and [cyclonedx-cli](https://github.com/CycloneDX/cyclonedx-cli/releases) and run the job's script from the repository root with Git Bash, setting `VERSION` and `GITHUB_REPOSITORY` first.

## WinGet

Quayside's WinGet package is `IEvangelist.Quayside`. The manifest lists all four installers, setup.exe first: it's `nullsoft`, installs per user with no admin prompt, and is what the README recommends. The MSI (`wix`, per machine) is there for `winget install IEvangelist.Quayside --scope machine`. Both install silently, and both keep updating themselves afterwards.

### First submission

The workflow can only update a package that's already in [microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs), so the first version goes in by hand. [`packaging/winget/`](../packaging/winget/) holds a validated manifest for 0.2.0, laid out as winget-pkgs expects:

```powershell
winget install Microsoft.WingetCreate
winget validate --manifest packaging\winget\manifests\i\IEvangelist\Quayside\0.2.0
wingetcreate submit packaging\winget\manifests\i\IEvangelist\Quayside\0.2.0
```

`wingetcreate submit` signs in to GitHub, forks winget-pkgs and opens the pull request. To submit a newer version instead, copy the folder, then update the version, URLs, `InstallerSha256` (from `Get-FileHash`) and each MSI's `ProductCode`. The package shows up in `winget search quayside` once the pull request merges.

### Later releases

After a Stable release is published, the `winget` job runs `wingetcreate update` with the four installer URLs and opens the pull request. It skips with a notice when the `WINGET_TOKEN` secret isn't set or the package isn't in winget-pkgs yet; Preview releases never go to WinGet. `WINGET_TOKEN` is a classic personal access token with the `public_repo` scope (fine-grained tokens don't work with wingetcreate), from an account that can fork winget-pkgs.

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
