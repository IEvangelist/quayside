# Releasing Quayside

Releases are built by [`.github/workflows/release.yml`](../.github/workflows/release.yml) when a version tag is pushed. Each one produces Windows installers (NSIS `.exe` and `.msi`, x64 and ARM64), preview builds for macOS (a `.dmg` each for Apple silicon and Intel) and Linux (`.AppImage`, `.deb` and `.rpm`, x64 and Arm64, and a Flatpak bundle for each), a signed `latest.json` that the app's updater reads, and a CycloneDX SBOM per Windows architecture. A Stable release then updates the Homebrew tap, the Scoop bucket and the Chocolatey package, once each is set up ([Package managers](#package-managers)), and its version in the [MCP Registry](#mcp-registry).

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

The workflow checks that the tag matches the app version and that the changelog has a section for it, runs the tests, builds every platform and the Flatpak bundles, attaches the SBOMs and the bundles, and publishes the release. For a Stable release it then runs the [package managers](#package-managers) workflow and lists the version in the [MCP Registry](#mcp-registry). The release build is smoke-tested earlier, in CI, so tag a commit whose CI passed (see [Smoke test](#smoke-test)). Submitting it to WinGet is a separate, manual workflow (see [WinGet](#winget)).

### Dry run

Before tagging a release that changes the build, the packaging or a workflow, run the release from its branch:

```powershell
gh workflow run release.yml --ref main
gh run watch (gh run list --workflow release.yml --limit 1 --json databaseId --jq '.[0].databaseId') --exit-status
```

A dry run builds every installer and both Flatpak bundles and keeps them as the run's artifacts for 7 days, makes the SBOMs, checks the package manager files against the latest release by installing each one on a runner, and checks `server.json` against the MCP Registry. It never gets the updater's signing key, so it builds without the updater's signed files, and it creates, changes and publishes nothing.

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

CI runs the script twice. The second run passes `--features all`, which starts Quayside with `QUAYSIDE_FEATURES=all` so every shipped Labs flag is on, checks that `features_list` reports the variable and each of those flags on, then visits every page again. Without `--features`, the script clears `QUAYSIDE_FEATURES` for the app whatever the shell has.

The script asks for the debugging port two ways: `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS`, and `QUAYSIDE_REMOTE_DEBUGGING_PORT`, which Quayside passes to WebView2 itself when it creates its window. The GitHub runner's WebView2 ignores the first once an app passes arguments of its own, which Quayside (through Wry) always does.

## macOS and Linux

Each runs in its own build job: `aarch64-apple-darwin` and `x86_64-apple-darwin` side by side on `macos-latest` (two builds in parallel finish far sooner than one universal build, which compiles both in a row), and `x86_64-unknown-linux-gnu` on `ubuntu-22.04` and `aarch64-unknown-linux-gnu` on `ubuntu-22.04-arm` (the oldest supported Ubuntu, so the AppImage and packages work with older glibc; the Arm runner builds natively, with no cross-compiling). The [Flatpak](#flatpak) bundles build in jobs of their own on `ubuntu-24.04` and `ubuntu-24.04-arm`, since the Flatpak brings its own runtime. tauri-action adds their entries (`darwin-aarch64`, `darwin-x86_64`, `linux-x86_64`, `linux-aarch64`) to `latest.json`, signed with the same updater key. Macs that installed a universal build update to the build for their own architecture. The smoke test and the SBOMs stay Windows only. Platform settings come from `src-tauri/tauri.macos.conf.json` and `src-tauri/tauri.linux.conf.json`, which Tauri merges over `tauri.conf.json`.

The DMG isn't signed or notarized yet, so Gatekeeper blocks it until the user opens it from the context menu. Signing it needs an Apple Developer Program membership (99 USD a year) and these repository secrets, which tauri-action passes to the bundler:

- `APPLE_CERTIFICATE` (a base64 Developer ID Application `.p12`), `APPLE_CERTIFICATE_PASSWORD` and `APPLE_SIGNING_IDENTITY`.
- `APPLE_ID`, `APPLE_PASSWORD` (an app-specific password) and `APPLE_TEAM_ID`, for notarization.

Add them to the tauri-action step's `env` for the macOS job only. Linux packages need no signing for the updater; the AppImage updates itself, and the `.deb` and `.rpm` update from a new download.

## Flatpak

[`packaging/flatpak/io.github.ievangelist.Quayside.yml`](../packaging/flatpak/io.github.ievangelist.Quayside.yml) builds Quayside from source on the GNOME runtime (`org.gnome.Platform` 51), with the SDK's Rust and Node extensions, and libayatana-appindicator from Flathub's [shared modules](https://github.com/flathub/shared-modules) for the tray icon. [`packaging/flatpak/build.sh`](../packaging/flatpak/build.sh) does the whole build: it installs the runtime, the SDK, its extensions and Flathub's own flatpak-builder (`org.flatpak.Builder`), checks out the shared modules at a pinned commit, writes the AppStream metainfo with the notes of the last ten releases from `CHANGELOG.md` (`metainfo.mjs`), builds, and with `--bundle` writes a single-file bundle. `release.yml` runs it on `ubuntu-24.04` and `ubuntu-24.04-arm` and attaches `Quayside_<version>_x86_64.flatpak` and `Quayside_<version>_aarch64.flatpak` to the release.

The ID is `io.github.ievangelist.Quayside`, a code hosting ID: Flathub only accepts a domain the project controls, and Quayside has none. Tauri's identifier, `dev.quayside.app`, stays as it is, so the data folder and the single-instance lock are the same as other Linux installs.

The sandbox has no engine CLIs, so Quayside runs them on the host. `cli::find_executable` asks the host where a program is (`src-tauri/src/flatpak.rs`) and hands back a one-line script in the app's cache that runs it through [`host-run`](../packaging/flatpak/host-run.sh) and `flatpak-spawn --host`. That covers every way Quayside starts a program, terminals included. `host-run` passes on the variables engine CLIs read (`DOCKER_*`, `CONTAINER_HOST`, `KUBECONFIG`, the proxy variables and a few more) and nothing else, works in the same folder when it's under home, and ends the host process when Quayside's side ends. The launcher points `TMPDIR` at the app's cache, so a file a host command writes, such as an image exported for a scan, has the same path in the sandbox. The MCP socket goes in `$XDG_RUNTIME_DIR/app/io.github.ievangelist.Quayside`, the one runtime folder all of the app's instances share, and agents are configured to start Quayside with the command Flatpak exports for it. Inside the Flatpak, Quayside doesn't install updates (`update_source` says so and the UI shows how to update) and **Start Quayside when you sign in** is off.

| Permission | Why |
|---|---|
| `--talk-name=org.freedesktop.Flatpak` | Runs `docker`, `podman`, `kubectl`, package managers and `pkexec` on the host |
| `--filesystem=home` | Compose projects, build contexts, bind mounts, `~/.quayside`, `~/.docker` and `~/.kube`; a path handed to a host command must name the same file there |
| `--filesystem=/run/docker.sock`, `xdg-run/docker.sock`, `xdg-run/podman:create` | The engine sockets, for the tools Quayside downloads and runs inside the sandbox (Trivy, Grype, Syft, kubectl) |
| `--own-name=dev.quayside.app.SingleInstance` | Tauri's single-instance plugin names its D-Bus service after Quayside's identifier |
| `--talk-name=org.kde.StatusNotifierWatcher`, `--filesystem=xdg-run/tray-icon:create` | The tray icon |
| `--talk-name=org.freedesktop.Notifications`, `--talk-name=org.freedesktop.secrets` | Notifications, and AI keys and registry tokens in the keyring |

[`.github/workflows/flatpak.yml`](../.github/workflows/flatpak.yml) builds both architectures when `packaging/flatpak/` or `flatpak.rs` changes, every week, and by hand (`gh workflow run flatpak.yml --ref <branch>`). After building it runs [`e2e.sh`](../packaging/flatpak/e2e.sh) against the runner's Docker Engine and Podman: the bridge runs `docker` and `podman` on the host and passes exit codes, standard input and engine variables through, keeps other variables in the sandbox, and ends the host program when its sandbox side is killed; then Quayside starts in the sandbox, an agent reaches it through `flatpak run ... mcp`, and it finds both engines and lists the host's containers. It also times the bridge against the same call on the host ([performance.md](performance.md#the-flatpaks-host-bridge)) and runs Flathub's linter on the manifest, the metainfo and the built repository. The manifest passes with one warning, `finish-args-flatpak-spawn-access`, which Flathub reviews as an exception. Two errors about screenshots in the built repository are expected: only Flathub's own build mirrors screenshots. Any other error fails the job.

To build and try it on a Linux desktop:

```sh
packaging/flatpak/build.sh --install
flatpak run io.github.ievangelist.Quayside
packaging/flatpak/e2e.sh          # needs docker, podman, xvfb-run and jq
```

### Flathub

Quayside isn't on Flathub. Nothing in the README or the docs should mention `flatpak install flathub io.github.ievangelist.Quayside` until the submission has merged. Submitting it is one-time work for the maintainer:

1. Flathub accepts development tools like Quayside only when upstream submits them and commits to supporting the Flatpak. Submit from the IEvangelist account, which also verifies the `io.github.ievangelist` ID.
2. Make the manifest build offline from source, as Flathub requires. Starting from this one: replace the `type: dir` source with `type: git` (the repository URL, the release tag and its commit), remove `build-args: [--share=network]`, add pnpm as an `archive` source per architecture (its standalone release, with `sha256` and `only-arches`), and change `echo bundle` to `echo flathub` so Quayside says Flathub updates it. Generate the dependencies with [flatpak-builder-tools](https://github.com/flatpak/flatpak-builder-tools) at that tag and add both files to the module's sources:
   ```sh
   python3 cargo/flatpak-cargo-generator.py <quayside>/src-tauri/Cargo.lock -o cargo-sources.json
   flatpak-node-generator pnpm <quayside>/pnpm-lock.yaml -o node-sources.json
   ```
   Then set `CARGO_HOME: /run/build/quayside/cargo` and `CARGO_NET_OFFLINE: "true"`, and install with `pnpm install --offline --frozen-lockfile`. Write the metainfo with `node packaging/flatpak/metainfo.mjs --out <dir>` and add it as a `file` source. This offline build hasn't run yet; build it with `flatpak run org.flatpak.Builder --user --force-clean builddir io.github.ievangelist.Quayside.yml` before submitting.
3. Fork [flathub/flathub](https://github.com/flathub/flathub), branch from `new-pr`, add the manifest, the two generated files and [flathub/shared-modules](https://github.com/flathub/shared-modules) as a git submodule named `shared-modules`, and open a pull request against `new-pr`. In its description, explain each permission with the reasons in the table above, and ask for the exception the linter's `finish-args-flatpak-spawn-access` warning needs: Quayside runs the host's engine CLIs, which a sandbox doesn't have.
4. Once a reviewer approves, Flathub creates `flathub/io.github.ievangelist.Quayside` and invites the account. Each Stable release then needs a pull request there with the new tag, commit and generated files.
5. After the first build is on Flathub, add it to [Install](../website/content/docs/install.md), [Updates](../website/content/docs/updates.md) and the README. Quayside already tells Flathub copies to update with `flatpak update`.

## Channels

- **Stable** reads `releases/latest/download/latest.json`. GitHub's "latest" skips prereleases, so a tag like `v0.2.0` reaches Stable.
- **Preview** reads the `channel-preview` release, which the workflow points at every new build, stable or not. Tag a preview as `v0.3.0-preview.1`; it's published as a prerelease and only Preview users get it.
- Copies installed with Scoop or from Flathub always check Stable and show no **Channel** choice, because the bucket and Flathub get Stable releases only. Flatpak bundles keep the choice, since every release, previews included, attaches them.

## Signing

- **Update signatures (required).** The updater only installs builds signed with Quayside's key. The public key is in `src-tauri/tauri.conf.json`. The private key is at `%USERPROFILE%\.quayside\updater.key` on the machine that created it, and in the repository secret `TAURI_SIGNING_PRIVATE_KEY`. It has no password, so `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` stays unset. Back the key up somewhere safe: if it's lost, existing installs can never update again.
- **Code signing (not yet).** Installers aren't Authenticode-signed, so a browser download shows a SmartScreen prompt on first run. Updates never do, because Quayside downloads them itself.

## SBOM

Each release has a CycloneDX 1.6 SBOM per architecture, `Quayside_<version>_x64.cdx.json` and `Quayside_<version>_arm64.cdx.json`. Each lists the Rust crates compiled into that architecture's build (from `cargo cyclonedx --target <triple> --no-build-deps`, so `[build-dependencies]` are left out) and the npm packages the frontend ships (from `pnpm sbom --prod --lockfile-only`, reading `pnpm-lock.yaml`). The two are merged under a `Quayside` component with `cyclonedx merge`, and the result is validated against the schema before it's attached. The tool versions are pinned in the workflow's `sbom` job, and pnpm's in `package.json`.

To generate one locally, install the same versions of [cargo-cyclonedx](https://github.com/CycloneDX/cyclonedx-rust-cargo/releases) and [cyclonedx-cli](https://github.com/CycloneDX/cyclonedx-cli/releases) and run the job's script from the repository root with Git Bash, setting `VERSION` and `GITHUB_REPOSITORY` first.

## Package managers

Homebrew, Scoop and Chocolatey aren't live yet. Their files are ready, and nothing in the README or the docs should offer them as a way to install Quayside until each one has published a release. Each needs a one-time setup by the maintainer, below.

| Package manager | Template | Publishes to | Secret | Updates installed copies |
|---|---|---|---|---|
| Homebrew (macOS) | [`packaging/homebrew/quayside.rb`](../packaging/homebrew/quayside.rb) | `Casks/quayside.rb` in the tap, [IEvangelist/homebrew-tap](https://github.com/IEvangelist/homebrew-tap) | `HOMEBREW_TAP_TOKEN` | The app's updater: the cask says `auto_updates true`, so `brew upgrade` leaves Quayside alone |
| Scoop (Windows) | [`packaging/scoop/quayside.json`](../packaging/scoop/quayside.json) | `bucket/quayside.json` in the bucket, [IEvangelist/scoop-bucket](https://github.com/IEvangelist/scoop-bucket) | `SCOOP_BUCKET_TOKEN` | `scoop update quayside`; Quayside sees it's a Scoop copy and doesn't install updates itself |
| Chocolatey (Windows) | [`packaging/chocolatey/`](../packaging/chocolatey) | The [community repository](https://community.chocolatey.org/packages/quayside) | `CHOCOLATEY_API_KEY` | The app's updater, through the per-machine MSI the package installs |

[`scripts/package-managers.mjs`](../scripts/package-managers.mjs) fills in each template from a Stable release: the version and every installer's SHA-256, from the digests GitHub recorded when they were uploaded. [`.github/workflows/package-managers.yml`](../.github/workflows/package-managers.yml) then installs each package on a runner (the cask on macOS, the Scoop manifest and the Chocolatey package on Windows), opens Quayside for 20 seconds, uninstalls it, and publishes. A package whose secret isn't set is skipped, with a notice in the run's log and summary saying which secret is missing. `release.yml` runs the workflow after each Stable release; run it by hand to publish a release again, such as after setting up a secret:

```powershell
gh workflow run package-managers.yml                              # dry run of the Latest release: writes and installs, publishes nothing
gh workflow run package-managers.yml -f tag=v0.12.0 -f dry_run=false
```

The tap's and the bucket's repositories default to IEvangelist/homebrew-tap and IEvangelist/scoop-bucket; the `HOMEBREW_TAP_REPO` and `SCOOP_BUCKET_REPO` repository variables change them.

### Homebrew

1. Create a public repository named `homebrew-tap` under the IEvangelist account (Homebrew finds `IEvangelist/homebrew-tap` as the tap `ievangelist/tap`), with a README and an empty `Casks` folder.
2. Create a [fine-grained personal access token](https://github.com/settings/personal-access-tokens/new) for that repository only, with **Contents** read and write, and save it: `gh secret set HOMEBREW_TAP_TOKEN --repo IEvangelist/quayside`.
3. Run the workflow with `-f dry_run=false` for the latest release. Then `brew install --cask ievangelist/tap/quayside` installs it.

Until the Mac app is signed and notarized, Gatekeeper blocks its first launch from Homebrew as it does from the DMG, and the cask's caveat says how to open it.

### Scoop

1. Create a public repository named `scoop-bucket` under the IEvangelist account, with a README and an empty `bucket` folder. Scoop's [bucket template](https://github.com/ScoopInstaller/BucketTemplate) adds a workflow that checks for new versions on its own; the manifest's `checkver` and `autoupdate` work with it, but the release workflow updates the bucket anyway.
2. Create a fine-grained token for that repository only, with **Contents** read and write, and save it: `gh secret set SCOOP_BUCKET_TOKEN --repo IEvangelist/quayside`.
3. Run the workflow with `-f dry_run=false`. Then `scoop bucket add quayside https://github.com/IEvangelist/scoop-bucket` and `scoop install quayside/quayside` install it.

### Chocolatey

1. Create an account on [community.chocolatey.org](https://community.chocolatey.org/account/Register), then copy its API key from the account page and save it: `gh secret set CHOCOLATEY_API_KEY --repo IEvangelist/quayside`.
2. Run the workflow with `-f dry_run=false`. The first version of a new package waits for a moderator's review, which can take days; later versions usually pass the automated checks on their own. Answer review comments on the package's page.
3. Once it's approved, `choco install quayside` installs it.

When a package manager publishes its first release, add it to [Install](../website/content/docs/install.md) and the README, and for Scoop, add it to [Updates](../website/content/docs/updates.md) next to the Flatpak, since Quayside leaves a Scoop copy's updates to Scoop.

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

### First submission checklist

1. Wait until the release you'll submit is published and marked Latest, with its four Windows installers attached (step 11 of the [release checklist](../.github/skills/release/SKILL.md)).
2. Create a 7-day `WINGET_TOKEN` ([Set up the token](#set-up-the-token)).
3. Run the dry run, download the `winget-manifests-<version>` artifact, and check `PackageIdentifier`, the four installers and their `ProductCode` values. On Windows, `winget validate` the folder too.
4. Run it with `-f dry_run=false` and open the winget-pkgs pull request from the log.
5. Sign Microsoft's CLA if its bot asks, from the token's account, and answer the moderator's comments there.
6. After it merges, check `winget search quayside` and `winget install IEvangelist.Quayside` on a PC without Quayside, then add WinGet to [Install](../website/content/docs/install.md) and the README.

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

[`server.json`](../server.json) lists Quayside's MCP server in the [official MCP Registry](https://registry.modelcontextprotocol.io) as `io.github.IEvangelist/quayside`. The server ships inside the app rather than as an npm, PyPI, NuGet or OCI package, so the listing has no `packages` and points to the MCP server docs through `websiteUrl`, as the registry's schema allows for servers embedded in a desktop app. Its icon is the website's `logo.svg`. `scripts/version.mjs` sets its version, and the version of any package it lists, with the app's.

[`scripts/server-json.test.mjs`](../scripts/server-json.test.mjs), part of `pnpm test`, checks `server.json` against the registry schema its `$schema` names. The registry publishes each schema at a dated URL and never changes it, so a copy lives in `scripts/mcp-registry/<date>/server.schema.json`. The test also checks the rules the schema can't express: the version matches the app's, the name is under `io.github.<owner>/` for the repository's owner, and the docs page and icon it links to exist. The description is 100 characters, the most the schema allows.

### Publishing

After a Stable release is published, `release.yml` runs [`.github/workflows/mcp-registry.yml`](../.github/workflows/mcp-registry.yml). Its **Publish** job takes `server.json` from the release's tag, makes sure it names the tag's version, and runs [`mcp-publisher`](https://github.com/modelcontextprotocol/registry/releases):

1. `mcp-publisher validate`, the registry's own checks.
2. `mcp-publisher login github-oidc`, which signs in with the job's GitHub OIDC token. No secret is involved: the registry lets a token from a workflow in a repository IEvangelist owns publish names under `io.github.IEvangelist/`, matching case. This is the only job that asks for `id-token: write`.
3. `mcp-publisher publish --skip-existing`. Publishing a version the registry already lists, with the same `server.json`, succeeds, so the job is safe to run again.
4. A read of the new version from the registry, linked from the job's summary.

Preview releases aren't listed, since the registry marks the highest version as the newest and a preview would replace the Stable listing.

The job is `continue-on-error`: when it fails, it's marked failed, but the release run passes and the release stays published. Its summary shows which step failed and the command that lists the release again once that's fixed:

```powershell
gh workflow run mcp-registry.yml -f dry_run=false -f tag=v0.12.0   # leave out -f tag for the release marked Latest
```

A run by hand starts from main, uses `server.json` at the tag and lists only published Stable releases. It also lists a release that came out before this workflow existed.

A dry run checks a branch's `server.json` without signing in: the version, `mcp-publisher validate` against the registry, that the docs page and icon load, and the version the registry lists now. The release workflow's dry run includes it.

```powershell
gh workflow run mcp-registry.yml --ref <branch>
```

Without the workflow, publish from a checkout of the release's tag, signed in to GitHub as IEvangelist: `mcp-publisher login github`, then `mcp-publisher publish --skip-existing`.

| Failure | Fix |
|---|---|
| `invalid audience` when signing in | `mcp-publisher` is older than the registry accepts. Update it (below) on main, then run the workflow again. |
| `403` when publishing | The name in `server.json` isn't under `io.github.IEvangelist/`, or the workflow ran in a repository IEvangelist doesn't own. |
| The registry already lists the version with different content | A listed version can't change. The next release lists the new `server.json`. |
| `mcp-publisher validate` reports a deprecated schema | The registry moved to a newer schema. Download it to `scripts/mcp-registry/<date>/server.schema.json`, point `$schema` at it and fix what `pnpm test` reports. The next release lists it. |
| `server.json at <tag> names version ...` | The release was tagged without `node scripts/version.mjs`. The next release lists the right version. |
| Publishing runs from main or a release tag | The workflow was started on another branch. Start it from main, the default. |

### Updating mcp-publisher

`mcp-registry.yml` pins `mcp-publisher` by version and SHA-256 in `MCP_PUBLISHER_VERSION` and `MCP_PUBLISHER_SHA256`, and Dependabot doesn't update them. To move to a newer [release](https://github.com/modelcontextprotocol/registry/releases), take the checksum of `mcp-publisher_linux_amd64.tar.gz` from its `registry_<version>_checksums.txt` and check that the registry's release workflow built the archive:

```powershell
$v = "1.8.45"
gh release download "v$v" --repo modelcontextprotocol/registry --pattern "mcp-publisher_linux_amd64.tar.gz*" --pattern "registry_${v}_checksums.txt"
Select-String 'mcp-publisher_linux_amd64\.tar\.gz$' "registry_${v}_checksums.txt"
cosign verify-blob --bundle mcp-publisher_linux_amd64.tar.gz.sigstore.json `
  --certificate-identity "https://github.com/modelcontextprotocol/registry/.github/workflows/release.yml@refs/tags/v$v" `
  --certificate-oidc-issuer https://token.actions.githubusercontent.com mcp-publisher_linux_amd64.tar.gz
```

Set both values in the workflow, then run the dry run from that branch.
