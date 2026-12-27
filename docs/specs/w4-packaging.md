# More ways to install

Backlog id `w4-packaging`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [w0-conflict-reducers](w0-conflict-reducers.md) |
| Touches | workflows, packaging, updates |

- Linux Arm64 builds in `release.yml` (AppImage, deb, rpm and their `linux-aarch64` updater entries), shipped since 0.10.0 ([#57](https://github.com/IEvangelist/quayside/pull/57)). They build on `ubuntu-22.04-arm`, the oldest supported Ubuntu, so the packages run on older glibc; the Flatpak, which brings its own runtime, builds on `ubuntu-24.04-arm`.
- A Flatpak, `packaging/flatpak/io.github.ievangelist.Quayside.yml`, built from source on the GNOME runtime. The ID is a code hosting ID because Flathub accepts only a domain the project controls, and `quayside.dev` isn't one. Engine CLIs run on the host through a shim and `flatpak-spawn --host` (`src-tauri/src/flatpak.rs`); the MCP socket sits where every instance and the host see it; agents start Quayside through Flatpak's exported command. `release.yml` attaches a bundle per architecture, and `.github/workflows/flatpak.yml` (its own path filter, weekly too) builds, lints with Flathub's linter and runs `packaging/flatpak/e2e.sh` against Docker Engine and Podman. `docs/releasing.md` has the Flathub submission guide.
- Homebrew cask, Scoop manifest (with `checkver` and `autoupdate`) and Chocolatey package templates in `packaging/`, rendered from a release's digests by `scripts/package-managers.mjs`. `.github/workflows/package-managers.yml` installs and opens each on a runner, then publishes to the tap, the bucket or the community repository when that secret is set and skips with a notice when it isn't. `release.yml` calls it for Stable releases. The WinGet checklist is in `docs/releasing.md`.
- Quayside installed from a Flatpak or with Scoop doesn't install its own updates: `update_source` tells the UI, which says how that copy updates. Flathub and Scoop copies check Stable only, the one channel those carry. Starting at sign-in is off inside a Flatpak.
- `release.yml` has a dry run (`workflow_dispatch`) that builds everything without the signing key or a release.
- Docs: `install.md` (Arm64 and the Flatpak), `updates.md`, `troubleshooting.md`, `docs/releasing.md` (one-time setup for each channel). CHANGELOG. Closes [#55](https://github.com/IEvangelist/quayside/issues/55) once Arm64 and Flatpak ship.
