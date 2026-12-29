# Linux desktop integration

Backlog id `linux-desktop`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [More ways to install](w4-packaging.md), [Install, upgrade and uninstall checks in CI](w4-install-tests.md) |
| Touches | `links.rs` and `links/xdg.rs`, `src/settings/sections/startup.tsx`, `src/lib/flatpakStartup.ts`, a new `flatpak` portal module (`flatpak/portal.rs`, `flatpak/startup.rs`), `release.yml` (SBOM), `ci.yml` (the portal stand-in), `install.yml` and `e2e/install.mjs`, `install.md` |

Why: three Linux gaps left by the packaging work.

- **Start at sign-in** is off in the Flatpak: the switch is disabled and its hint sends you to your desktop's startup settings. A Flatpak can't write `~/.config/autostart` itself, but the XDG Background portal does it for the app.
- Every Linux copy registers `quayside://` links at its first start with the deep-link plugin's `register_all()`, which writes `~/.local/share/applications/quayside-handler.desktop` and a line in `~/.config/mimeapps.list`. Uninstalling the .deb or .rpm leaves both, so links go to a program that's gone until you remove them by hand (install.md has the command).
- The release SBOM doesn't list the musl C library linked into `quayside-wsl-relay` (noted in docs/releasing.md).

## Start at sign-in in the Flatpak

- Ask the Background portal (`org.freedesktop.portal.Background.RequestBackground`) with `autostart: true`, `commandline: ["quayside", "--minimized"]` (the flag `tray::MINIMIZED_FLAG` already names) and a reason ("Start Quayside when you sign in"). The portal writes the host's autostart entry and answers on a Request object's `Response` signal. Turning the switch off asks again with `autostart: false`.
- Use zbus, which is already in the dependency tree; check the version in `Cargo.lock` and add no second D-Bus crate.
- The switch shows what the portal answered. When the desktop has no Background portal (`org.freedesktop.portal.Desktop` lacks the interface, or the call fails), the switch stays disabled with today's hint. When the user refuses in the desktop's own dialog, the switch goes back to off and says "Your desktop didn't allow it." A desktop that agrees but adds no entry (response 0 with `autostart` false) leaves the switch off with a message.
- The portal can't be asked whether autostart is on. Quayside keeps what it last asked for in its settings, shows that, and treats a refusal as off.
- `org.freedesktop.portal.Background` needs no extra `finish-args` in the Flatpak manifest; check that the manifest's `--talk-name` list doesn't block it.

## quayside:// links from packages

- The .deb and .rpm declare the handler in the desktop file they install: `MimeType=x-scheme-handler/quayside;` in `/usr/share/applications/<name>.desktop`. Check what Tauri's bundler writes from `plugins.deep-link.desktop.schemes`, and add it through the bundler's desktop template if it's missing. The package's own scripts (or the desktop database trigger) make it the default.
- An installed package skips `register_all()`. Tell a package from an AppImage by the path the executable runs from (`/usr/bin` or `/usr/lib`) and the `APPIMAGE` variable the AppImage runtime sets. This lives in `links/xdg.rs` (`packaged`): `InstallKind` has no fact for it, and its JSON stays as it is.
- At start, an installed package removes a `quayside-handler.desktop` an earlier version wrote, and the `mimeapps.list` lines that point at it, leaving every other line as it was. The same goes for the line `update-desktop-database` wrote in that folder's `mimeinfo.cache`, which `xdg-mime query default` reads too. A handler that starts another program that's still there (an AppImage kept alongside) stays.
- The AppImage keeps registering itself, since nothing else can; install.md says how to remove its files.

## SBOM

- `release.yml`'s SBOM step adds musl as a component of `quayside-wsl-relay`, with the version the target's toolchain linked (read from the build, not typed in), its licence (MIT) and a purl. The relay's crates that only Linux builds use (`libc`) go under it too, since the SBOM lists the crates of the Windows build. Remove the note in docs/releasing.md.

## Tests

- Rust: the portal request's options and the `Response` parsing (0 granted, 1 refused, 2 failed), against recorded message bodies. Removing an old handler from a `mimeapps.list` fixture with other handlers and comments in it, which stay byte for byte. The package and AppImage detection.
- A portal stand-in on a private session bus in CI (`dbus-run-session`, a small service that answers `RequestBackground` and records the call), driven by a test that turns the switch's command on and off: `ubuntu-latest`, Linux only.
- Install checks: after installing the .deb and the .rpm and starting Quayside, `xdg-mime query default x-scheme-handler/quayside` names the package's desktop file and no `quayside-handler.desktop` exists; after uninstalling, nothing of Quayside's is left in `~/.local/share/applications` or `mimeapps.list`. An upgrade from the previous release's package removes the handler that release wrote.
- Vitest/DOM: the Start at Login switch in a Flatpak with a portal, without one, and after a refusal.
- The release SBOM, checked in the release dry run: musl is listed under the relay.

## Performance

| Measure | Budget |
|---|---|
| Start-up | Nothing added to the first window's time: the handler cleanup and the portal run after the window shows, once |
| The portal call | Only when the switch is used |

## Docs

- [install.md](../../website/content/docs/install.md): the removal commands per package (no handler files for .deb and .rpm), and what the AppImage writes.
- [settings.md](../../website/content/docs/settings.md): Start at Login in the Flatpak.
- [releasing.md](../releasing.md): the SBOM note removed.
- `CHANGELOG.md` under Unreleased. No new screenshots: the switch looks as it does on other systems.
