# More ways to install

Backlog id `w4-packaging`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [w0-conflict-reducers](w0-conflict-reducers.md) |
| Touches | workflows |

- Linux Arm64 builds on `ubuntu-24.04-arm` in `release.yml` (AppImage, deb, rpm and updater entries).
- A Flatpak manifest, `packaging/flatpak/dev.quayside.Quayside.yml`, with a CI build check and a Flathub submission guide.
- A Homebrew cask template and a release job that updates the project's tap (its token comes from the maintainer); a Scoop manifest with autoupdate; a Chocolatey package with a push step (its API key comes from the maintainer); and the WinGet checklist.
- Docs: `install.md` for each channel. CHANGELOG. Closes [#55](https://github.com/IEvangelist/quayside/issues/55) once Arm64 and Flatpak ship.
