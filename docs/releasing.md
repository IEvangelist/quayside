# Releasing Quayside

Releases are built by [`.github/workflows/release.yml`](../.github/workflows/release.yml) when a version tag is pushed. Each one produces Windows installers (NSIS `.exe` and `.msi`, x64 and ARM64) and a signed `latest.json` that the app's updater reads.

## Cut a release

1. Add a `## [x.y.z] - yyyy-mm-dd` section to [`CHANGELOG.md`](../CHANGELOG.md). It becomes the GitHub release notes and the "What's new" text in the update dialog, so write it for people using the app.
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

The workflow checks that the tag matches the app version and that the changelog has a section for it, runs the tests, builds both architectures, and publishes the release.

## Channels

- **Stable** reads `releases/latest/download/latest.json`. GitHub's "latest" skips prereleases, so a tag like `v0.2.0` reaches Stable.
- **Preview** reads the `channel-preview` release, which the workflow points at every new build, stable or not. Tag a preview as `v0.3.0-preview.1`; it's published as a prerelease and only Preview users get it.

## Signing

- **Update signatures (required).** The updater only installs builds signed with Quayside's key. The public key is in `src-tauri/tauri.conf.json`. The private key is at `%USERPROFILE%\.quayside\updater.key` on the machine that created it, and in the repository secret `TAURI_SIGNING_PRIVATE_KEY`. It has no password, so `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` stays unset. Back the key up somewhere safe: if it's lost, existing installs can never update again.
- **Code signing (Azure Artifact Signing).** This removes Windows SmartScreen's warning. What's set up:
  - Account `quayside-signing` in resource group `rg-quayside-signing` (East US, Basic tier) in your personal "Visual Studio Enterprise" subscription, billed to an Individual account as personal validation requires.
  - Managed identity `id-quayside-release` with the *Artifact Signing Certificate Profile Signer* role on that account only.
  - A federated credential so GitHub Actions signs in with OIDC from the repo's `release` environment, which only `v*` tags can use. No secret is stored.
  - Environment variables `AZURE_CLIENT_ID`, `AZURE_TENANT_ID`, `AZURE_SUBSCRIPTION_ID`, `TRUSTED_SIGNING_ENDPOINT` and `TRUSTED_SIGNING_ACCOUNT`.

  The workflow signs the app and installers with signtool and the Artifact Signing client during bundling, so the updater signature covers the signed files. It switches on when the `release` environment has a `TRUSTED_SIGNING_PROFILE` variable. To finish:
  1. In the Azure portal, open **quayside-signing > Identity validations > New identity**, choose **Individual** and **Public**, and complete the validation with your government ID.
  2. Once it's approved, create a Public Trust certificate profile with its validation ID:
     ```powershell
     az trustedsigning certificate-profile create -g rg-quayside-signing --account-name quayside-signing -n quayside --profile-type PublicTrust --identity-validation-id <id>
     ```
  3. Turn signing on: `gh variable set TRUSTED_SIGNING_PROFILE --env release --repo IEvangelist/quayside --body quayside`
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
