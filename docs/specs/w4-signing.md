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
