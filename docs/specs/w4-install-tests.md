# Install, upgrade and uninstall checks in CI

Backlog id `w4-install-tests`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [w0-conflict-reducers](w0-conflict-reducers.md) |
| Touches | workflows |

- Windows (`windows-latest`): a silent NSIS install per user and an MSI install per machine, launch, upgrade from the previous release, and uninstall, leaving only the documented user data.
- Linux: deb on Ubuntu, rpm in a Fedora container and the AppImage, each installed, launched under xvfb, upgraded and uninstalled.
- macOS: mount the DMG, copy the app, launch it, upgrade it and remove it. `install.yml` does this and replaces `mac-launch.yml`.
- After a release, the same checks on its Arm64 installers and the Intel DMG, which need no build.
- A runbook in `docs/testing.md` for the live suite on a real Mac, the part of [#52](https://github.com/IEvangelist/quayside/issues/52) that needs a Mac. Closes [#53](https://github.com/IEvangelist/quayside/issues/53) when green.

Built as `.github/workflows/install.yml` and `e2e/install.mjs` ([releasing.md](../releasing.md#install-checks)). The checks found that an MSI copy registered `quayside://` again under HKCU, which its uninstall left behind; `src-tauri/src/links.rs` now compares the registered program as a file.
