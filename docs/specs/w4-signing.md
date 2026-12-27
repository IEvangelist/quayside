# Signed installers and a notarized Mac app

Backlog id `w4-signing`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [w0-conflict-reducers](w0-conflict-reducers.md) |
| Touches | workflows |

- `release.yml`: Windows signing through SignPath's GitHub Action (or Azure Trusted Signing), skipped when the secrets are absent; macOS `codesign` with the hardened runtime, plus `xcrun notarytool` and stapling, skipped the same way; verification with `signtool verify` and `spctl --assess`.
- `docs/releasing.md` lists the exact secrets and the one-time setup for the maintainer, and [#14](https://github.com/IEvangelist/quayside/issues/14) and [#54](https://github.com/IEvangelist/quayside/issues/54) are updated.
- Check: actionlint, zizmor, and a dry run on a branch without secrets proving the skip path. Docs: `install.md` once signing is live. CHANGELOG.

As built:

- The **check** job turns each platform on when all its secrets are set, skips it with a notice when none are, and fails the release when only some are. A dry run never signs and says what a release would do.
- Windows: the builds keep their installers as artifacts, and **sign-windows** sends all four to SignPath in one request (`packaging/signpath/artifact-configuration.xml`: each MSI and the app inside it, the NSIS installer on the outside only), waits for the approval and checks them with `scripts/verify-windows-signatures.ps1`. SignPath gets a read-only token. **publish** then makes the updater signatures for the signed files with `tauri signer sign`, checks them against the key in `tauri.conf.json` (`scripts/updater-manifest.mjs`) and adds them to `latest.json`. Azure Artifact Signing, formerly Trusted Signing, can replace the SignPath step; `docs/releasing.md` has the steps.
- macOS: Tauri signs with the hardened runtime and `src-tauri/Entitlements.plist` (microphone, and library validation off for the dictation libraries), notarizes and staples; the DMG is notarized and stapled too. `scripts/verify-macos-signature.sh` checks the app, the DMG and the updater archive.
- The CHANGELOG entry and the `install.md` changes wait for the first signed release, since nothing changes for people until then (`docs/releasing.md`, "The first signed release").
