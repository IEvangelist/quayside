# Releasing Quayside

Releases are built by [`.github/workflows/release.yml`](../.github/workflows/release.yml) when a version tag is pushed. Each one produces Windows installers (NSIS `.exe` and `.msi`, x64 and ARM64), preview builds for macOS (a `.dmg` each for Apple silicon and Intel) and Linux (`.AppImage`, `.deb` and `.rpm`, x64 and Arm64, and a Flatpak bundle for each), a signed `latest.json` that the app's updater reads, a CycloneDX SBOM per Windows architecture, and the sources and notices of the [microVM runtime](#the-microvm-runtime). Once their secrets are set, SignPath signs the Windows installers and the microVM runtime's OpenVMM, and the Mac app is signed and notarized ([Signing](#signing)). A Stable release then updates the Homebrew tap, the Scoop bucket and the Chocolatey package, once each is set up ([Package managers](#package-managers)), its version in the [MCP Registry](#mcp-registry), and the [Microsoft Store](#microsoft-store).

## Cut a release

The full checklist, in order, is [.github/skills/release/SKILL.md](../.github/skills/release/SKILL.md): checking CI on main, accounting for new contributors, the changelog, the version, a blog post, tagging and confirming the website updated. AI agents load it as a skill. The short version:

1. Merge the notes for the release into [`CHANGELOG.md`](../CHANGELOG.md):
   ```powershell
   node scripts/changelog.mjs release 0.2.0
   ```
   Changes land as [fragments](#changelog-fragments) in `changes/`, and this moves them, with anything under `## [Unreleased]`, into a `## [0.2.0] - yyyy-mm-dd` section. It becomes the GitHub release notes, the "What's new" text in the update dialog and a section of the website's release notes, so edit it for people using the app, in the shape below. Preview what the release will get with `node scripts/release-notes.mjs 0.2.0` once the tag exists locally.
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

The workflow checks that the tag matches the app version, that the changelog has a section for it and that no fragment is left in `changes/`, runs the tests (once more when they fail, with a **Flaky test** warning), builds every platform and the Flatpak bundles, signs the installers it has secrets for, attaches the SBOMs and the bundles, and publishes the release. When SignPath signs the Windows installers, the run waits for you to [approve the signing request](#approve-a-release). For a Stable release it then runs the [package managers](#package-managers) workflow, lists the version in the [MCP Registry](#mcp-registry) and submits it to the [Microsoft Store](#microsoft-store). Every published release then gets the [install checks](#install-checks) on its own installers. The release build is smoke-tested earlier, in CI, so tag a commit whose CI passed (see [Smoke test](#smoke-test)). Submitting it to WinGet is a separate, manual workflow (see [WinGet](#winget)).

### Dry run

Before tagging a release that changes the build, the packaging or a workflow, run the release from its branch:

```powershell
gh workflow run release.yml --ref main
gh run watch (gh run list --workflow release.yml --limit 1 --json databaseId --jq '.[0].databaseId') --exit-status
```

A dry run builds every installer and both Flatpak bundles and keeps them as the run's artifacts for 7 days, makes the SBOMs and the microVM runtime's sources, checks the package manager files against the latest release by installing each one on a runner, and checks `server.json` against the MCP Registry. It never gets the updater's signing key, so it builds without the updater's signed files, and it creates, changes and publishes nothing. Nothing is code signed either: the **Windows signing** and **macOS signing** notices in its summary say what a release would do with the secrets as they're set now.

## Write the release notes

Each release's section reads as a short story of the release:

1. A lead paragraph of two or three sentences: what the release is about and who it's for. Skip it only for a one-line fix release.
2. Themes as `###` headings, in sentence case, biggest first (like "Kubernetes apps beside your Compose apps" or "Accessibility"). Each theme opens with a sentence when it needs one, then bullets for the specifics. End with "Other fixes" for what doesn't fit a theme. The website's share card shows the first four theme headings, so make them read well on their own.
3. Links to the work. End a theme's opening sentence or a bullet with its issue and commits, as full links so they work in the app and on the website too (a bare `#12` only links on GitHub): `([#9](https://github.com/IEvangelist/quayside/issues/9), [982064e](https://github.com/IEvangelist/quayside/commit/982064e))`. Link a pull request instead of the commits when the change came in through one. `git log --format="%h %s%n%b" v0.2.1..HEAD` lists the commits with their `Fixes #` lines.

Write plain sentences with straight ASCII punctuation; bold only the names of buttons and commands, never the start of every bullet. The website's prose rules in [`.github/skills/writing-whip/SKILL.md`](../.github/skills/writing-whip/SKILL.md) apply.

Don't write a compare link, a contributor list or the pull requests: [`scripts/release-notes.mjs`](../scripts/release-notes.mjs), run by the workflow's `check` job, appends them below the section. It compares a Stable release with the previous Stable one (so the link covers every preview in between) and a preview with the tag before it, takes the contributors from GitHub's compare API (bots left out), marks first contributions (logins with no commit before the previous release) and the pull requests from commit subjects ending in `(#n)`. The website adds its own compare link next to each release.

## Changelog fragments

Each change that people using the app would notice adds a file to [`changes/`](../changes/README.md) instead of a line in `CHANGELOG.md`, so changes that land together touch different files. A shared `## [Unreleased]` section conflicted in every batch.

```md
---
section: Other fixes
---

- A followed log keeps its place when new lines arrive ([#123](https://github.com/IEvangelist/quayside/issues/123)).
```

`section` names the `###` heading the notes go under. [`scripts/changelog.mjs`](../scripts/changelog.mjs) does the rest:

| Command | What it does |
|---|---|
| `node scripts/changelog.mjs preview` | Prints the next release's notes: what's under `## [Unreleased]`, then each fragment under its section. Sections keep the order they first appear in, and Other changes and Other fixes come last. |
| `node scripts/changelog.mjs release <version>` | Writes those notes into `CHANGELOG.md` as `## [<version>] - <date>`, below an empty `## [Unreleased]`, and deletes the fragments. `--date yyyy-mm-dd` sets the date. |
| `node scripts/changelog.mjs check` | Fails on a fragment the release couldn't merge, and on a released section that differs from the copy in its release's tag. CI's `changelog` job runs it. `release.yml` runs it with `--release <version>`, which also fails while a fragment is left. |

Bullets under `## [Unreleased]` still work, and the release merges them first. The website's release notes show both under "Coming in the next release".

A section counts as released once its tag exists, so the release author can edit a new section until it's tagged. From then on its text is what the GitHub release and the update dialog showed, and CI fails when it changes: a bullet for a later change belongs in a fragment. A change made on purpose to old notes, such as a product's new name, is pinned in [`scripts/changelog-rewrites.json`](../scripts/changelog-rewrites.json) with the hash of the new text and the reason, and the failed check prints the line to add. The sections rewritten before the check existed are pinned there too.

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

## Install checks

[`.github/workflows/install.yml`](../.github/workflows/install.yml) installs Quayside on clean GitHub runners the way people do, with each installer in its own job: the setup.exe and the MSI on `windows-latest`, the `.deb` and the AppImage on `ubuntu-latest`, the `.rpm` in a `fedora:45` container and the Apple silicon DMG on `macos-latest`. [`e2e/install.mjs`](../e2e/install.mjs) runs each job's checks in order and stops at the first failure:

1. It installs the release before, turns on its MCP server the way the switch on the AI page does, and starts it. The app has to answer through `quayside mcp` as that version within 30 seconds, keep running for 15 more, and its window has to load: the window looks for engines as soon as its page loads, and the check finds that in Quayside's own log.
2. It installs the new build over it the way Quayside's updater runs installers: the setup.exe with `/P /UPDATE`, the MSI with `/passive`, and the AppImage and the app bundle replaced in place. The new version has to start the same way and keep every file the old one wrote. Releases up to 0.11.2 kept their settings in the app's config folder, so an upgrade from one of them also checks that the first launch moved everything to `.quayside` except what [`home.rs`](../src-tauri/src/home.rs) leaves. On Linux it checks where `quayside://` links go, as `xdg-mime query default` answers: to the desktop file the `.deb` or `.rpm` installs, with no `quayside-handler.desktop` in `~/.local/share/applications` and no line naming one in the MIME lists (releases up to 0.11.2 wrote both, and the new version's first start removes them), and to the AppImage's own `quayside-handler.desktop`.
3. It uninstalls the way the [install docs](../website/content/docs/install.md#uninstall) say and checks that the program, its shortcuts, its entry in the Apps list, its `quayside://` registration and the package's files are gone; a `.deb` or `.rpm` also has to leave nothing about links in `~/.local/share/applications` or the MIME lists. Then it runs the command the docs give for that OS, and for the AppImage the one after it, and looks again: anything named after Quayside, or a MIME list line about its links, that's still there fails the job. A new folder Quayside starts writing fails it until the docs say how to remove it.
4. It installs the new build on the now clean machine, starts it, checks a package's links again and uninstalls it. The setup.exe is uninstalled with **Delete the application data**, which has to leave only `.quayside`.

The job summary times each step and gives the installer's size and how much it installs. The app's output, its own logs and the installers' logs are kept as artifacts for a week.

It runs weekly and by hand on a build of the branch, and after each release on the published installers:

```powershell
gh workflow run install.yml --ref <branch>                   # build from the branch
gh workflow run install.yml -f tag=v0.12.0                   # a published release
gh workflow run install.yml -f tag=v0.12.0 -f from=v0.10.0   # upgrading from an older one
```

A branch build is built the way [`pr-installer.yml`](../.github/workflows/pr-installer.yml) builds: no updater signature and no LTO. Between releases, main still has the last release's version, and an installer can't upgrade a copy to the version it already has, so the build gets the next patch version from `scripts/version.mjs`. Nothing is committed. The updater's own download and signature check aren't covered: a branch build has no signature, and an installed release only takes updates signed with the release key.

`release.yml` calls it once a release is published, on that release's installers. Each job checks the installer for its runner's processor. A branch build is checked on x64 and Apple silicon. A published release needs no build, so its Arm64 installers and Intel DMG are checked too, on `windows-11-arm`, `ubuntu-26.04-arm` and `macos-26-intel`. The jobs read the registry with PowerShell 7 where a runner has it: Windows PowerShell takes over 20 seconds to start on `windows-11-arm`. The removal command from the docs still runs in Windows PowerShell, which every Windows has.

To try one installer on a machine you can throw away, run `node e2e/install.mjs check --kind <nsis|msi|deb|rpm|appimage|dmg> --from v0.11.2 --to <tag or folder> --on-this-machine`; it deletes Quayside's settings and data.

## macOS and Linux

Each runs in its own build job: `aarch64-apple-darwin` and `x86_64-apple-darwin` side by side on `macos-latest` (two builds in parallel finish far sooner than one universal build, which compiles both in a row), and `x86_64-unknown-linux-gnu` on `ubuntu-22.04` and `aarch64-unknown-linux-gnu` on `ubuntu-22.04-arm` (the oldest supported Ubuntu, so the AppImage and packages work with older glibc; the Arm runner builds natively, with no cross-compiling). The [Flatpak](#flatpak) bundles build in jobs of their own on `ubuntu-24.04` and `ubuntu-24.04-arm`, since the Flatpak brings its own runtime. tauri-action adds their entries (`darwin-aarch64`, `darwin-x86_64`, `linux-x86_64`, `linux-aarch64`) to `latest.json`, signed with the same updater key. Macs that installed a universal build update to the build for their own architecture. The smoke test and the SBOMs stay Windows only. Platform settings come from `src-tauri/tauri.macos.conf.json` and `src-tauri/tauri.linux.conf.json`, which Tauri merges over `tauri.conf.json`.

Once the Apple secrets are set, Tauri signs and notarizes the Mac app and the DMG is notarized too ([macOS](#macos)). Linux packages need no signing for the updater; the AppImage updates itself, and the `.deb` and `.rpm` update from a new download.

## WSL relay

The Windows installers carry the relay Quayside copies into WSL distros ([Docker inside WSL distros](../website/content/docs/wsl-integration.md)), as `wsl-relay\quayside-wsl-relay` beside the app. The same binary is the command runner of each [microVM sandbox](#the-microvm-runtime) (`quayside-wsl-relay mux`), which Quayside copies into the VM as it boots. The **wsl-relay** job builds it first, natively on `ubuntu-24.04` and `ubuntu-24.04-arm`: a static musl binary from `src-tauri/wsl-relay` with the `relay` profile (optimized for size, with LTO, stripped), about 620 KB. Each Windows build downloads its own architecture's copy and adds it as a resource with `--config wsl-relay.json`. The job also reads the version of the musl it linked, for the [SBOM](#sbom). CI's **wsl-relay** job builds it the same way on every change to it, lints and tests it on both architectures, and fails past 1 MiB. Its tests run the multiplexer against the Perl one it replaced, where the runner has Perl.

## The microVM runtime

[microVM sandboxes](../website/content/docs/sandboxes.md#microvms-on-windows) download their runtime from the [NVX](https://github.com/microsoft/nvx) release Quayside pins, not from Quayside's release: OpenVMM, a Linux kernel, an Alpine initramfs and an Ubuntu image. NVX's development releases are binary-only, and the kernel and much of the initramfs are GPL, so each Quayside release carries their corresponding source. The **microvm-runtime** job runs [`scripts/microvm-runtime.sh`](../scripts/microvm-runtime.sh), which:

1. Downloads the NVX release named in [`nvx-release.json`](../src-tauri/src/sandbox/microvm/nvx-release.json), and checks it, its `openvmm.exe` and the kernel's configuration against their pins and NVX's `SOURCE-MANIFEST.json`.
2. Builds `microvm-linux-source-<kernel>.tar.gz` (the patched kernel source and its configuration) with NVX's `create-linux-source-archive`, and `microvm-alpine-source-<tag>.tar.gz` (the exact Alpine recipes and upstream sources of the initramfs's packages) with NVX's `collect-alpine-sources`, from a checkout of NVX at the pinned commit. The Alpine collector reads the recipes from [Alpine's aports mirror on GitHub](https://github.com/alpinelinux/aports), since Alpine's GitLab refuses clones from CI runners, and runs `abuild` in a Docker container.
3. Writes `microvm-runtime-NOTICES.md`: each component, its license and where its source is, then the license texts and NVX's own notices. The initramfs's and the Ubuntu image's package lists go with it. Canonical publishes the Ubuntu packages' source.

**publish** attaches all of it to the release. **sign-windows** signs the `openvmm.exe` the job kept ([Windows](#windows)), and **publish** attaches it gzipped as `openvmm-<NVX tag>.exe.gz`. The app downloads that copy from its own release when it's there and NVX's unsigned one when it isn't. It checks either by OpenVMM's PE digest: the SHA-256 of the file without its checksum, its certificate table's directory entry and the table, which are all that signing changes ([`scripts/pe-digest.py`](../scripts/pe-digest.py), and `pe_digest` in `src-tauri/src/sandbox/microvm/release.rs`). A dry run builds the sources and publishes nothing, and so does CI's **microvm** job on a pull request that changes the pin or these scripts, and on every manual run.

To move to a newer NVX release, change the pins in `src-tauri/src/sandbox/microvm/release.rs` and `nvx-release.json` together (a test holds them to each other), run the microVM live tests (`cargo test --lib -- --ignored microvm::live --test-threads=1` from `src-tauri`), and run CI by hand to build the new sources. When OpenVMM's product version changes, nothing else does: **sign-windows** passes it to SignPath.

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

| Signature | Covers | Turned on by | Until then |
|---|---|---|---|
| Updater | Every file in `latest.json`. Quayside installs an update only if it verifies with the public key in `src-tauri/tauri.conf.json` | `TAURI_SIGNING_PRIVATE_KEY`, already set | No release goes out without it |
| Windows code signing | Both MSIs and the `quayside.exe` inside each, both NSIS installers, and the OpenVMM microVM sandboxes run | SignPath ([Windows](#windows)) | The installers aren't signed, and a browser download shows a SmartScreen prompt on first run. microVM sandboxes run NVX's unsigned OpenVMM |
| macOS signing and notarization | The app, the DMG and the app in the updater's archive | An Apple Developer ID ([macOS](#macos)) | The app isn't signed or notarized, and Gatekeeper blocks its first launch until it's opened from the context menu |

Each release's **check** job decides what gets signed. A platform is signed when every secret and variable it needs is set, and skipped with a notice in the run's summary while none of them is. When only some are set, the release fails in **check**, before anything is built, with an error that names what's missing. A dry run never signs, and its notices say what a release would do. Updates never show a SmartScreen or Gatekeeper prompt, signed or not, because Quayside downloads them itself.

### Updater signatures

The public key is in `src-tauri/tauri.conf.json`. The private key is at `%USERPROFILE%\.quayside\updater.key` on the machine that created it, and in the repository secret `TAURI_SIGNING_PRIVATE_KEY`. It has no password, so `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` stays unset. Back the key up somewhere safe: if it's lost, existing installs can never update again.

Code signing changes a file's bytes, so a file's updater signature has to be made after it's code signed. On macOS, Tauri signs and notarizes the app before it makes the updater's archive and signs that. SignPath signs the Windows installers after Tauri built them, so when SignPath is set up the Windows builds make no updater files. Once the signed installers are back, **publish** signs each one with `tauri signer sign --app-version`, checks each signature against the key in `tauri.conf.json`, for that file and that version, with [`scripts/updater-manifest.mjs`](../scripts/updater-manifest.mjs), uploads the installers and adds them to `latest.json` the way tauri-action would. A signature the updater would refuse stops the release before it's published.

### Windows

[SignPath Foundation](https://signpath.org) gives open source projects a free code signing certificate, used through [SignPath.io](https://about.signpath.io). The certificate is issued to SignPath Foundation, so Windows names SignPath Foundation as the publisher. SignPath signs only builds it can trace to the repository: the installers reach it as an artifact of the release run, it checks the run that built them, and a person approves every release.

On a release:

1. The two Windows builds keep their installers as artifacts instead of uploading them.
2. **sign-windows** submits the four installers and the microVM runtime's `openvmm.exe` in one signing request, with the app's version and OpenVMM's, through [SignPath's action](https://github.com/SignPath/github-action-submit-signing-request). SignPath signs them as [`packaging/signpath/artifact-configuration.xml`](../packaging/signpath/artifact-configuration.xml) says: the `quayside.exe` inside each MSI, then the MSI, then each NSIS installer, and `openvmm.exe` with OpenVMM's own product name and version. SignPath can't sign the app inside an NSIS installer, so the `.exe` installer is signed on the outside only and the `quayside.exe` it installs isn't signed. The MSI installs a signed one.
3. The job waits up to four hours for the approval. Then [`scripts/verify-windows-signatures.ps1`](../scripts/verify-windows-signatures.ps1) runs `signtool verify /pa` on every installer, on the `quayside.exe` it reads out of each MSI and on `openvmm.exe`, and checks that each signature has a timestamp and that one certificate made them all. The signed `openvmm.exe` must also have the PE digest the app pins ([The microVM runtime](#the-microvm-runtime)). A failure stops the release before it's published.
4. **publish** makes the updater signatures and adds the installers to the release ([Updater signatures](#updater-signatures)).

SignPath reads the run with the job's own token, which can only read (`actions: read` and `contents: read`). The jobs that write to the release never hand their token to SignPath.

#### Set up SignPath

1. Apply to [SignPath Foundation](https://signpath.org/apply). Its [conditions](https://signpath.org/terms.html) that touch Quayside:
   - A "Code signing policy" on the project's home page and download page. The text is below; add it to the README and [Install](../website/content/docs/install.md) once SignPath Foundation accepts the project.
   - Multi-factor authentication on GitHub and SignPath for everyone with a role in that policy.
   - The conditions rule out tools that scan a system for exploitable weaknesses, and allow scanning software artifacts during development. Say in the application that the [Security](../website/content/docs/security.md) page is the second kind: it checks container images against vulnerability databases.
2. Once SignPath Foundation has set up the organization and the project:
   - Install the [SignPath GitHub App](https://github.com/apps/signpath) on the repository, and link the project to the trusted build system **GitHub.com**.
   - Make [`packaging/signpath/artifact-configuration.xml`](../packaging/signpath/artifact-configuration.xml) the project's default artifact configuration. Its product name and version restrictions are the metadata rules SignPath Foundation requires. A project set up before microVM sandboxes needs it again: it now takes `openvmm.exe` and an `openvmmVersion` parameter. OpenVMM is Microsoft's, MIT-licensed and prebuilt by NVX's CI; if SignPath won't sign a program the repository doesn't build, drop its `pe-file` entry, the `openvmm.exe` download and check in **sign-windows**, and the upload in **publish**, and microVM sandboxes keep running NVX's unsigned copy.
   - Add yourself as an approver on the `release-signing` signing policy, add a CI user that can submit to it, and copy that user's API token.
3. Save the token and the organization ID in the repository. The project and signing policy slugs default to `quayside` and `release-signing`; set `SIGNPATH_PROJECT_SLUG` and `SIGNPATH_SIGNING_POLICY_SLUG` only when SignPath used other names.
   ```powershell
   gh secret set SIGNPATH_API_TOKEN --repo IEvangelist/quayside
   gh variable set SIGNPATH_ORGANIZATION_ID --repo IEvangelist/quayside --body <organization ID>
   gh variable set SIGNPATH_PROJECT_SLUG --repo IEvangelist/quayside --body <project slug>
   gh variable set SIGNPATH_SIGNING_POLICY_SLUG --repo IEvangelist/quayside --body <signing policy slug>
   ```
4. Run a [dry run](#dry-run). Its **Windows signing** notice says a release would sign.

The code signing policy, for the README and [Install](../website/content/docs/install.md):

```markdown
## Code signing policy

Free code signing provided by [SignPath.io](https://about.signpath.io), certificate by [SignPath Foundation](https://signpath.org).

- Committers and reviewers: [David Pine](https://github.com/IEvangelist)
- Approvers: [David Pine](https://github.com/IEvangelist)

This program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it. See the [privacy policy](https://ievangelist.github.io/quayside/docs/privacy).
```

#### Approve a release

When a tag's run reaches **sign-windows**, a notice in the run asks for the approval, and SignPath emails the approvers. Open the request in SignPath, check that it names the tag, its commit and the version, and approve it. The job carries on once SignPath has signed the installers. If nobody approves within four hours, the job fails and the release stays a draft: deny the request in SignPath, then run `gh run rerun <run id> --failed` to send a new one.

#### Azure Artifact Signing instead

[Azure Artifact Signing](https://learn.microsoft.com/azure/artifact-signing/), formerly Trusted Signing, is a paid Azure service that issues the certificate in your own name once Microsoft has verified your identity. Its [quickstart](https://learn.microsoft.com/azure/artifact-signing/quickstart) says individual developers have to be in the United States or Canada. Switching to it changes **sign-windows** and **check**, and nothing after them:

1. In Azure, create an Artifact Signing account, complete identity validation and create a Public Trust certificate profile.
2. Register an app in Microsoft Entra ID with a federated credential for this repository's `v*` tags, and give it the **Artifact Signing Certificate Profile Signer** role on the certificate profile. The workflow signs in with GitHub's OIDC token, so there's no secret.
3. Give **sign-windows** `id-token: write` and replace its SignPath step with the steps below, then have **check** look for these variables instead of the SignPath ones.
   ```yaml
   - run: Copy-Item unsigned signed -Recurse
   - uses: azure/login@dd104cccd42cbd608de2c6d3d0c5822097a29b4e # v3.1.1
     with:
       client-id: ${{ vars.AZURE_CLIENT_ID }}
       tenant-id: ${{ vars.AZURE_TENANT_ID }}
       subscription-id: ${{ vars.AZURE_SUBSCRIPTION_ID }}
   - uses: azure/artifact-signing-action@c7ab2a863ab5f9a846ddb8265964877ef296ee82 # v2.0.0
     with:
       endpoint: ${{ vars.ARTIFACT_SIGNING_ENDPOINT }}
       signing-account-name: ${{ vars.ARTIFACT_SIGNING_ACCOUNT }}
       certificate-profile-name: ${{ vars.ARTIFACT_SIGNING_PROFILE }}
       files-folder: signed
       files-folder-filter: msi,exe
       file-digest: SHA256
       timestamp-digest: SHA256
       description: Quayside
       description-url: https://ievangelist.github.io/quayside/
   ```

Artifact Signing signs only the files it's given and can't open an MSI, so the check in step 3 of a release would fail on the unsigned `quayside.exe` inside it. Either drop that check for the MSI, or sign the app during the build with Tauri's [`bundle.windows.signCommand`](https://v2.tauri.app/distribute/sign/windows/). With `signCommand`, Tauri signs `quayside.exe` before it packs both installers, so the app inside the NSIS installer is signed too.

### macOS

Signing the Mac app takes an [Apple Developer Program](https://developer.apple.com/programs/) membership, 99 USD a year. On a release, each macOS build:

1. Builds the app. Tauri signs it with the Developer ID certificate, the hardened runtime and [`src-tauri/Entitlements.plist`](../src-tauri/Entitlements.plist), has Apple's notary service check it, staples the ticket, signs the DMG and makes the updater's archive from the signed app.
2. Notarizes and staples the DMG too, since [Apple recommends](https://developer.apple.com/forums/thread/125512) notarizing the outermost container, and puts it on the draft release in place of the one tauri-action uploaded.
3. Runs [`scripts/verify-macos-signature.sh`](../scripts/verify-macos-signature.sh). The app, the app inside the DMG and the app inside the updater's archive each have to pass `codesign --verify --deep --strict`, run with the hardened runtime and exactly the entitlements in the file, be accepted by Gatekeeper's `spctl --assess` as notarized, and have a stapled ticket. The DMG has to pass `codesign --verify`, `spctl --assess` and `xcrun stapler validate`. Tauri only warns when it skips notarization, so this check is what keeps an unnotarized build out of a release.

The hardened runtime refuses some things unless the app is entitled to them. Quayside's entitlements:

| Entitlement | Why |
|---|---|
| `com.apple.security.device.audio-input` | [Dictation](../website/content/docs/ai.md#dictation) records from the microphone |
| `com.apple.security.cs.disable-library-validation` | Dictation's on-device model loads sherpa-onnx and ONNX Runtime, which Quayside downloads on first use and checks against pinned SHA-256s. They're ad-hoc signed, with no team ID, and [library validation](https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.security.cs.disable-library-validation) only loads libraries signed by Apple or with the app's own team ID |

WebKit runs JavaScript in its own process, so the app needs no JIT entitlement.

#### Set up Apple signing

1. Join the Apple Developer Program with the Apple ID that will publish Quayside.
2. Create a **Developer ID Application** certificate (in Xcode: **Settings** > **Accounts** > **Manage Certificates** > **+**), and export it from Keychain Access, with its private key, as a `.p12` with a password.
3. Create an [app-specific password](https://support.apple.com/102654) for the Apple ID, which notarization signs in with, and find the team ID in the [membership details](https://developer.apple.com/account).
4. Save them as repository secrets from a Mac, then delete the `.p12`:
   ```sh
   base64 -i DeveloperID.p12 | gh secret set APPLE_CERTIFICATE --repo IEvangelist/quayside
   gh secret set APPLE_CERTIFICATE_PASSWORD --repo IEvangelist/quayside   # the .p12's password
   gh secret set APPLE_ID --repo IEvangelist/quayside                     # the Apple ID's email address
   gh secret set APPLE_PASSWORD --repo IEvangelist/quayside               # the app-specific password
   gh secret set APPLE_TEAM_ID --repo IEvangelist/quayside
   ```
5. Run a [dry run](#dry-run). Its **macOS signing** notice says a release would sign.

Tauri reads the signing identity from the certificate, so there's no `APPLE_SIGNING_IDENTITY` to set. Changing the Apple ID's password revokes its app-specific passwords; save a new one as `APPLE_PASSWORD` when that happens.

### Check that signing worked

The release run's summary shows it: **check** lists what's signed, **sign-windows** has a row for every Windows signature, and each macOS build has a table for its app, DMG and updater archive. **publish** runs only when every row passed. To check a published release yourself on Windows:

```powershell
gh release download v0.12.0 --repo IEvangelist/quayside --pattern '*_x64_en-US.msi' --pattern '*_x64-setup.exe' --dir signed-check
Get-AuthenticodeSignature signed-check\* | Format-List Path, Status, SignerCertificate, TimeStamperCertificate
```

`Status` is `Valid` and the signer is SignPath Foundation. On a Mac:

```sh
gh release download v0.12.0 --repo IEvangelist/quayside --pattern '*_aarch64.dmg'
spctl --assess --type open --context context:primary-signature -v Quayside_0.12.0_aarch64.dmg
xcrun stapler validate Quayside_0.12.0_aarch64.dmg
```

`spctl` says `accepted` with `source=Notarized Developer ID`, and `stapler` says the validate action worked.

### The first signed release

Nothing changes for people until a release is signed, so these wait for that release:

1. Add a line to its `CHANGELOG.md` section saying which installers are now signed.
2. Download each signed installer in a browser, on a PC or a Mac that has never run Quayside, and note what SmartScreen or Gatekeeper shows.
3. Change what the docs say about unsigned installers to match: [Install](../website/content/docs/install.md), [Updates](../website/content/docs/updates.md), [Troubleshooting](../website/content/docs/troubleshooting.md) ("SmartScreen warns about the installer"), the README's install section, and the packaging row in [compatibility.md](compatibility.md).
4. For macOS, remove the caveat from [`packaging/homebrew/quayside.rb`](../packaging/homebrew/quayside.rb) and the sentence about it under [Homebrew](#homebrew), and drop `--except=signing` from the `brew audit` step in `package-managers.yml`.
5. On a Mac that ran an unsigned copy, update to the signed one and check that dictation and saved AI keys still work, allowing any prompt macOS shows.
6. Close [#14](https://github.com/IEvangelist/quayside/issues/14) for Windows or [#54](https://github.com/IEvangelist/quayside/issues/54) for macOS.

## SBOM

Each release has a CycloneDX 1.6 SBOM per architecture, `Quayside_<version>_x64.cdx.json` and `Quayside_<version>_arm64.cdx.json`. Each lists the Rust crates compiled into that architecture's build (from `cargo cyclonedx --target <triple> --no-build-deps`, so `[build-dependencies]` are left out) and the npm packages the frontend ships (from `pnpm sbom --prod --lockfile-only`, reading `pnpm-lock.yaml`). The two are merged under a `Quayside` component with `cyclonedx merge`. The [WSL relay](#wsl-relay) is a library in that build, and the installers also carry it built for Linux with musl, so `scripts/sbom-relay.mjs` adds what that build links under the relay's component: the crates only Linux builds use, such as `libc` (from `cargo cyclonedx` for the relay's musl target), and musl itself, with the version the **wsl-relay** job read from the Rust toolchain's `libc.a` it linked, its MIT license and `pkg:generic/musl@<version>` as its purl. The result is validated against the schema before it's attached. The tool versions are pinned in the workflow's `sbom` job, and pnpm's in `package.json`.

To generate one locally, install the same versions of [cargo-cyclonedx](https://github.com/CycloneDX/cyclonedx-rust-cargo/releases) and [cyclonedx-cli](https://github.com/CycloneDX/cyclonedx-cli/releases), add the musl targets (`rustup target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl`) and write each one's musl version where the job downloads it:

```sh
for t in x86_64-unknown-linux-musl aarch64-unknown-linux-musl; do
  mkdir -p "relay-musl/wsl-relay-musl-$t"
  node scripts/sbom-relay.mjs musl "$(rustc --print sysroot)/lib/rustlib/$t/lib/self-contained/libc.a" > "relay-musl/wsl-relay-musl-$t/musl-version"
done
```

Then run the job's script from the repository root with Git Bash, setting `VERSION` and `GITHUB_REPOSITORY` first.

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

## Microsoft Store

Quayside is in the Microsoft Store as `DavidPine.Quayside` (Store ID `9NGZ6NBPP5SG`, <https://apps.microsoft.com/detail/9NGZ6NBPP5SG>, under David Pine's individual developer account), first published December 31, 2026 from 0.14.0. The first submission asked for the `unvirtualizedResources` capability and the Store refused it, so the package doesn't ask for it. Each Stable release submits itself once the [Store's secrets](#set-up-store-publishing) are set.

The Store copy is an MSIX package, built from the same `quayside.exe` as the installers by [`scripts/msix.ps1`](../scripts/msix.ps1) with [`packaging/msix/AppxManifest.xml`](../packaging/msix/AppxManifest.xml). The Store signs the package when it accepts it, so it needs no SignPath certificate, and the Store installs its updates. Differences from an installer's copy, all in [`src-tauri/src/msix.rs`](../src-tauri/src/msix.rs) and the manifest:

| | Installer's copy | Store's copy |
|---|---|---|
| Updates | Quayside's updater | The Store. `update_source` answers `store` and Quayside only tells you a release is out |
| `quayside` in a terminal | `bin\quayside.cmd`, added to the user's PATH | The manifest's `quayside.exe` execution alias, a console app so the shell waits for it |
| `quayside://` links | Registered under HKCU at each start | Declared in the manifest; Quayside never registers it |
| Start at sign-in | The autostart plugin's Run key, with `--minimized` | The manifest's `QuaysideStartup` task. Windows can't pass arguments to it, so Quayside asks how it was activated |
| Agents' MCP config and WSL distros' relay | The path of `quayside.exe` | The execution alias, which stays the same across updates |
| Log and cache folders | `%LOCALAPPDATA%\dev.quayside.app` | The same folder when an installer's copy made it; otherwise the package's private copy of it, `%LOCALAPPDATA%\Packages\DavidPine.Quayside_5cdy9yqhwgc1t\LocalCache\Local\dev.quayside.app` |

Windows virtualizes the package's writes to AppData and HKCU. A folder it creates directly under `%LOCALAPPDATA%` or `%APPDATA%` goes to the package's private copy, which the package sees in place of the real one and nothing else does; anything it writes inside a folder that's already there, a new file or a rename included, lands in the real one. HKCU\Software writes stay private. So:

- The data folder, `~/.quayside`, isn't in AppData and is the same for both copies. Moving from an installer's copy to the Store's keeps your settings.
- VS Code's and Claude Desktop's MCP settings are in folders those apps made (`%APPDATA%\Code`, `%APPDATA%\Claude`), so Quayside's changes to them land where the agents read them. Quayside only writes them when the folder is there.
- `msix::on_disk` puts the log and cache folders straight in the private copy when the real ones aren't there, so **Show in Folder** opens a folder that exists.

The Store reviews `runFullTrust` by hand, from the reason given in the submission's **Submission options**: Quayside runs engine CLIs and talks to pipes outside its package. It refused `unvirtualizedResources`, which would have turned virtualization off. The Store also refuses a second app with no Start entry (a "headless" app) from new publishers, which is why the `quayside` alias is a console alias on the one app rather than an app of its own.

### Try the package locally

With Windows' Developer Mode on, register the layout without signing it:

```powershell
pnpm tauri build --no-bundle
pwsh -File scripts\msix.ps1 -Exe src-tauri\target\release\quayside.exe -Register
```

Quit any other Quayside first, or single-instance hands every launch to it. Start the package from Start, as Quayside. `Get-AppxPackage DavidPine.Quayside | Remove-AppxPackage` removes it. Without `-Register`, the script packs `target\msix\Quayside_<version>_<arch>.msix` with MakeAppx from the Windows SDK. Pass `-Relay` with the WSL relay to include Docker in WSL distros. The identity defaults to the one Partner Center gives Quayside (**Product management** > **Product identity**), which the Store checks on upload.

### On a release

1. Each Windows build packs its `quayside.exe` and WSL relay into an MSIX with the script, as `Quayside_<version>_<arch>.msix`, and keeps it as a `msix-<target>` artifact. Nothing is built twice.
2. For a Stable release, once it's published, the **store** job joins the x64 and Arm64 packages into `Quayside_<version>.msixbundle` with MakeAppx, keeps it as the `msixbundle` artifact for 30 days, and submits it with the [Microsoft Store Developer CLI](https://learn.microsoft.com/windows/apps/publish/msstore-dev-cli/overview) (`msstore publish --replacePackages`). That makes a new submission from the last published one, with the bundle in place of its packages and the listing as it was.
3. The Store certifies the submission and publishes it on its own, usually within a day. Partner Center emails the account when it passes or fails, and `msstore submission status 9NGZ6NBPP5SG` says where it is.

Preview releases don't go to the Store. A dry run builds both packages and the bundle and submits nothing, so it checks that the packages build. CI's **smoke** job packs the MSIX from its own build, registers it with Developer Mode on the runner and runs `quayside --version` through the alias, so a manifest Windows would refuse fails the pull request.

The job is skipped with a notice while none of the four secrets is set; then upload the `msixbundle` artifact in Partner Center (**Packages**, then **Submit to the Store**). With only some set, it fails. A submission the Store refuses, or one the job couldn't send, leaves the GitHub release published: fix what the Store's report asks for and upload the artifact by hand, or submit it again from a checkout with `msstore publish`.

### Set up Store publishing

The CLI signs in to Partner Center as an app in a Microsoft Entra tenant, so the account needs a tenant and an app with the Manager role. [Microsoft's guide](https://learn.microsoft.com/windows/apps/publish/msstore-dev-cli/github-actions) has the same steps with screenshots.

1. In [Partner Center](https://partner.microsoft.com/dashboard), open **Account settings** (the gear) > **Tenants**, and choose **Create** to make a new Microsoft Entra tenant for the account, or **Associate** to use one you have. An individual developer account has none until you do this.
2. Still in **Account settings**, open **User management** > **Microsoft Entra applications** and choose **Create Microsoft Entra application** (or **Add Microsoft Entra application** for one you registered in the [Entra admin center](https://entra.microsoft.com)). Give it the **Manager** role.
3. Open the app and choose **Add new key**. Copy the **Client ID**, the **Key** (shown once) and the **Tenant ID**.
4. Copy the **Seller ID** from **Account settings** > **Legal info** > **Developer** (or **Identifiers**).
5. Save all four in the repository:

   ```powershell
   gh secret set STORE_TENANT_ID --repo IEvangelist/quayside
   gh secret set STORE_SELLER_ID --repo IEvangelist/quayside
   gh secret set STORE_CLIENT_ID --repo IEvangelist/quayside
   gh secret set STORE_CLIENT_SECRET --repo IEvangelist/quayside
   ```

6. Partner Center's keys expire after one or two years. Put a reminder in your calendar to add a new key and update `STORE_CLIENT_SECRET` before then; a release with an expired key fails its **store** job and leaves the rest of the release as it is.

### Still to do

1. Check the elevated actions (WSL doctor, usbipd) and Docker in WSL distros, whose relay starts the bridge through the `quayside` execution alias, in a Store install.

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

## The extension SDK

`@quayside/extension-sdk` in `packages/extension-sdk` is published to npm by hand, by the maintainer, when its API changes; Quayside's releases don't publish it. Its version follows its own changes, not the app's. Before publishing:

1. `pnpm exec vitest run packages/extension-sdk` and `pnpm exec tsc -p packages/extension-sdk/tsconfig.json` pass. The tests hold the SDK's methods, permissions and manifest schema to what `src-tauri/src/extensions/quayside` accepts.
2. Raise `version` in `packages/extension-sdk/package.json`, and say what changed in `CHANGELOG.md`.
3. From `packages/extension-sdk`: `npm publish --access public`, signed in as the package's owner. Its `prepublishOnly` script builds `dist` first.

The manifest schema the SDK ships is also on the website at `/schemas/quayside-extension.json`, copied by `website/scripts/sync.mjs` on every deploy. That's the address a manifest names in `$schema`.