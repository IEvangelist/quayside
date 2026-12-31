---
title: Managed settings
description: Lock or preset Quayside's settings, Labs features, updates, proxy, certificates, registries, signed images, AI providers and MCP server for everyone in your organization, collect a summary from each install, and deploy it all with Group Policy, Intune, a macOS configuration profile, a file on Linux or the MSI.
share: Quayside settings your organization sets
---

An organization can set parts of Quayside on every computer it manages: lock a setting such as the update channel, start new installs from a value people can still change, turn [Labs](/docs/labs) features on or off, set the proxy, the certificates Quayside trusts and the registry mirrors it uses, limit the registries it pulls from, require signed images, limit the AI providers people can choose, and turn the MCP server on or off. It can also collect a summary from each install and send Quayside's own downloads through an internal mirror. Quayside reads the policy when it starts. The policy never leaves the computer.

::shot settings-managed | Updates settings with Install updates and the channel locked by the organization, each marked Set by your organization

## Policy locations

Quayside reads every place below, in this order. When two places set the same key, the first one wins, so a policy for one account can't undo a policy for the whole computer.

| OS | Place | Applies to |
|---|---|---|
| Windows | `HKLM\SOFTWARE\Policies\Quayside` | Every user of the computer |
| Windows | `HKCU\SOFTWARE\Policies\Quayside` | One account |
| macOS | `/Library/Managed Preferences/<user>/dev.quayside.app.plist` | One account |
| macOS | `/Library/Managed Preferences/dev.quayside.app.plist` | Every user of the computer |
| Linux | `/etc/quayside/policy.json` | Every user of the computer |
| Any | The JSON file `QUAYSIDE_POLICY_FILE` names | Trying a policy out. It comes last, so it can't undo the others |

Every place holds the same keys. Quayside reads them again each time it starts, and when someone selects **Read Again** in **View Policy**, which also puts a changed proxy or certificate in effect at once. It takes under a millisecond, apart from reading certificate files, which happens in the background.

## Locked settings and View Policy

A setting the policy locks shows a lock and "Set by your organization", and its control is unavailable. Hovering the lock shows where the policy sets it, and **Reset** leaves it alone. A Labs feature the policy turns on or off shows the same lock, and one it hides leaves Labs. In **Settings** > **Network**, each proxy setting the policy locks is read-only with the same note. In **Settings** > **Registries**, a registry whose mirrors the policy sets has the note too, and its mirrors can be tested but not changed.

**Settings** > **About** starts with **Managed by your organization** and **View Policy**, which lists each key with its value and where it's set. Secret values, such as reporting headers and passwords in URLs, stay masked there and in support bundles.

::shot settings-managed-policy | View Policy: each key the organization set, grouped by section, with its value and the registry key that set it

Quayside skips a key it doesn't know and a value it can't use, and applies everything else. **View Policy** lists each skipped key and why, and [Diagnostics](/docs/diagnostics) shows the same under **Managed settings**.

## Keys

The policy is schema version 1. Keys are written as JSON names; the registry and configuration profiles use the same names, with a capital first letter allowed, so `Updates\Channel` in the registry is `updates.channel`.

| Key | Value | Effect |
|---|---|---|
| `version` | `1` | The schema the policy follows |
| `features.<id>` | `on`, `off` or `hidden` | Turns a Labs feature on or off and holds it there. `hidden` also leaves it out of Labs. Each feature's page gives its id |
| `settings.<name>` | A value, or `{ "value": ..., "locked": false }` | A value alone locks the setting. With `"locked": false`, it's where a new install starts and where **Reset** goes |
| `updates.channel` | `stable` or `preview` | Locks the [update](/docs/updates) channel |
| `updates.mode` | `auto`, `notify` or `manual` | Locks **Install updates** |
| `ai.off` | `true` or `false` | Turns [AI](/docs/ai) off in Quayside |
| `ai.allowedProviders` | A list of `copilot`, `openAi` and `local` | The AI providers people can choose. Others are unavailable on the AI page |
| `mcp.enabled` | `true` or `false` | Turns the [MCP server](/docs/mcp-server) on or off and locks it |
| `mcp.defaultPolicy.<scope>` | `ask`, `allowChanges` or `readOnly` | What agents may do on an `engine`, a `kube` context or a `sandbox` until someone picks a level on the AI page |
| `network.mode` | `system`, `manual`, `pac` or `off` | How Quayside finds a proxy, as in [Settings > Network](/docs/network-settings) |
| `network.httpProxy`, `network.httpsProxy` | A proxy address, such as `http://proxy.contoso.com:8080` | The proxies for `http://` and `https://` addresses in Manual mode. An empty HTTPS proxy uses the HTTP one |
| `network.bypass` | A list of hosts, domains such as `.contoso.com`, addresses, networks such as `10.0.0.0/8`, and `<local>` | What skips the proxy in Manual mode |
| `network.pacUrl` | An `http://`, `https://` or `file://` URL | The auto-config script in PAC mode |
| `network.certificates` | A list of full paths to PEM or DER files, or PEM certificates | Certificates Quayside and the tools it runs trust beside the system's, such as the root of a proxy that inspects HTTPS |
| `network.containerProxy` | `true` or `false` | **Pass the proxy to new containers** |
| `network.containerCertificates` | `true` or `false` | **Trust added certificates in new containers** |
| `registries.mirrors` | Each registry, such as `docker.io`, with a list of mirrors in the order to try them | The [mirrors](/docs/settings#mirrors) Quayside and its engines use for each registry it names |
| `registries.allow` | A list of registries, such as `mcr.microsoft.com`, `*.azurecr.io` or `ghcr.io/contoso` | The only registries Quayside pulls, pushes, builds and runs images from. See [Allowed registries](#allowed-registries) |
| `registries.requireSigned` | `true`, or a list of signers | Containers start only from images cosign verifies. See [Signed images](#signed-images) |
| `tools.mirror` | An `https://` URL | Where Quayside downloads its own tools. See [Tool downloads from a mirror](#tool-downloads-from-a-mirror) |
| `bundles.publicKey` | The full path of a `.pem` or `.pub` file, or an Ed25519 public key in PEM | The key [offline bundles](/docs/offline) must be signed with. See [Signed offline bundles](#signed-offline-bundles) |
| `reporting.endpoint` | An `https://` URL of your organization's collector | Where [organization reporting](#organization-reporting) sends |
| `reporting.headers` | Header names and values, such as an API key | Sent with each report. View Policy masks the values |
| `reporting.interval` | Minutes between reports, from 5 to 1440 | 60 when it isn't set |
| `reporting.includeNames` | `true` or `false` | Whether reports carry this computer's name, the user name and image names |

Each `network` key but `certificates` locks its value. Give it as `{ "value": ..., "locked": false }` to set where Quayside starts until someone saves their own network settings. Quayside always trusts the policy's certificates: Settings > Network lists each one with "Added by your organization", and it can't be removed there. A certificate file that can't be read is skipped and logged, and the rest still apply. The two container switches pass the proxy and the trusted certificates to containers made after they turn on; [New containers](/docs/network-settings#new-containers) says what containers get.

`registries.mirrors` locks the mirrors of each registry it names, in its order, and leaves other registries to the person. Give it as `{ "value": { ... }, "locked": false }` to set where Quayside starts until someone saves their own mirrors. Quayside's own registry reads use the mirrors at once, and engines get them from **Apply…** under **Mirrors in engines** in Settings > Registries. A mirror's address can't hold a sign-in, since engines refuse one there: sign in to the mirror as to any registry.

A boolean can be `true` and `false`, `1` and `0`, or a registry DWORD.

### Settings a policy can set

| Name | Values |
|---|---|
| `language` | `system`, `en`, `de`, `es`, `fr`, `ja`, `pt-BR` or `zh-Hans`. `en` keeps the window in English (see [Language](/docs/settings#language)) |
| `theme` | `system`, `light` or `dark` |
| `palette` | `galvanized`, `harbor`, `graphite`, `linen`, `sage`, `dusk`, `ink`, `mondrian`, `midnight` or `contrast` |
| `accent` | `pinkink`, `orange`, `blue`, `maroon`, `green`, `teal`, `violet`, `rose`, `mondrian`, `amber` or `graphite` |
| `accentReach` | `subtle`, `tinted` or `vivid` |
| `density` | `comfortable` or `compact` |
| `motion` | `system` or `reduced` |
| `textScale` | `90`, `100`, `110`, `120`, `150` or `200` |
| `fontUi`, `fontMono`, `fontProse` | A font family, or an empty string for Quayside's own |
| `desktopNotifications`, `notifyOnSuccess`, `notifyOnFailure`, `notifyOnDisconnect` | `true` or `false` |
| `logTimestamps`, `logWrap` | `true` or `false` |
| `logMaxLines` | Lines of container log to keep, from 1,000 to 1,000,000 |
| `diagnosticsDays`, `diagnosticsMaxMb` | Days and megabytes of Quayside's own logs to keep |
| `closeToTray`, `sidebarCollapsed`, `nativeTitleBar` | `true` or `false` |
| `scanWith` | `all`, `trivy` or `grype` |
| `updateMode`, `updateChannel` | As `updates.mode` and `updates.channel` |
| `imageUpdateChecks` | `off`, `daily` or `weekly`: whether Quayside checks images for updates on its own (see [Check for updates](/docs/images#check-for-updates)). Locking it to `off` keeps Quayside from asking registries about updates unless someone presses **Check for Updates** |
| `singleKeyShortcuts` | `true` or `false`: whether keys such as `?` act without Ctrl or Alt (see [Keyboard](/docs/settings#keyboard)) |
| `flightRecordMb` | Megabytes each sandbox's flight record may grow to, from 1 to 1,024 (see [Sandboxes](/docs/settings#sandboxes)) |
| `flightEventsShown` | Events the Flight Recorder tab loads, from 500 to 50,000 |
| `flightStepSeconds` | Seconds <kbd>Shift</kbd> and an arrow move the flight recorder's playhead, from 1 to 3,600 |
| `imageSuggestions` | `true` or `false`: whether the [Dockerfile editor's completion](/docs/dockerfile-editor#completion) asks registries for images, tags and digests. Locking it to `false` keeps completion to the engine's images, Quayside's list and the file's stages |

## Allowed registries

`registries.allow` lists the only registries Quayside takes images from on this computer. Each entry is one of these:

- A host, such as `mcr.microsoft.com`. A host without a port allows every port; `registry.contoso.com:5000` allows that port alone.
- A wildcard for subdomains, such as `*.azurecr.io`. It allows `contoso.azurecr.io` but not `azurecr.io` itself.
- A host and a path, such as `ghcr.io/contoso`. It allows `ghcr.io/contoso/api` but not `ghcr.io/contoso-labs/api`.

Docker Hub is `docker.io`, and `index.docker.io` and `registry-1.docker.io` count as `docker.io`. `docker.io/library` allows Docker Hub's official images, such as `redis` and `nginx`. An empty list allows no registry.

The list holds everywhere Quayside fetches or publishes an image: pulls and pushes, **Run** when the image isn't on the engine yet, builds (each image a Dockerfile's `FROM`, `COPY --from` and `RUN --mount=from=` lines name, with build arguments filled in, and caches in a registry), Bake, Compose apps (checked before anything starts), [templates](/docs/templates), every image Kubernetes YAML names in **Play Kubernetes YAML**, [sandboxes](/docs/sandboxes), [Quayside extensions](/docs/extension-api#ship-it-as-an-image) installed from an image, the [Docker API](/docs/docker-api), where Docker's plugin pulls, upgrades and pushes and Swarm's service creates and updates count as pulls of the plugin or image they name, agents through the [MCP server](/docs/mcp-server), and [Explore](/docs/explore). An image already on the engine still runs, and an image ID always names one.

A refusal names the key and the registry, never the whole list: "Your organization doesn't allow images from docker.io (registries.allow)." **Settings** > **Organization** lists each registry, and **Check an image** there answers as you type. From a terminal, `quayside policy check <image>` answers the same, and agents ask with `check_image_allowed`.

::shot registry-blocked | Explore with Docker Hub left out by the policy: the tab's ban mark, the reason, and Not allowed on each card

Quayside's own helper images come from Docker Hub: BusyBox, Alpine, `nicolaka/netshoot` and `alpine/socat`. Allow `docker.io/library`, `docker.io/nicolaka/netshoot` and `docker.io/alpine/socat`, or carry them in an [offline bundle](/docs/offline), which loads them into the engine.

Through the Docker API, Quayside reads the Dockerfile of a classic build (`DOCKER_BUILDKIT=0`) as its context streams in. A BuildKit build, the docker CLI's default, reads its Dockerfile through a session Quayside can't see, so its base images aren't checked there; builds in Quayside are. On Apple's engine, builds and starts through the Docker API aren't checked.

Quayside reads each Docker API request the way the engine will. It refuses a request whose path reads one way before decoding and another after (an encoded `/`), a backslash in a path, a checked parameter given twice, and a classic build whose Dockerfile it can't read: a link where the Dockerfile should be, a context compressed with xz, bzip2 or zstd, or a context from a URL. Podman's own routes under `/libpod/` are checked as Docker's are, and so are restarts, pod starts and `kube play`.

### Windows' list for WSL Containers

Windows has a list of its own for WSL Containers, which WSL's Group Policy template and Intune write: string values `AllowedRegistry1`, `AllowedRegistry2` and so on under `HKLM\SOFTWARE\Policies\WSL\WSLContainerRegistryAllowlist`. Quayside reads it as a second list that limits WSL Containers only, after the organization's own, and its refusal names it: "Windows doesn't allow WSL Containers to use images from docker.io (WSLContainerRegistryAllowlist)." **Read Again** in **View Policy** reads it again.

## Signed images

`registries.requireSigned` lets a container start only from an image whose signature [cosign](https://github.com/sigstore/cosign) verifies:

- `true` accepts any signature cosign can verify keyless, through Sigstore's public log.
- A list names the signers. Each is an identity, such as `https://github.com/contoso/*`, where `*` matches any run of characters, or a public key: PEM text, an `https://` URL ending in `.pub` or `.pem`, or the full path of a key file. `*` alone accepts any signer, as `true` does.

Quayside downloads cosign the first time the policy asks for it, through `tools.mirror` when the policy names one. It checks an image by its registry digest before a container from it starts or restarts, from Quayside, Podman's pods and **Play Kubernetes YAML**, sandboxes, agents and the Docker API, and before a [Quayside extension](/docs/extension-api#ship-it-as-an-image) installs from it, and remembers a verified digest for 7 days. An image built on this computer or loaded from a file has no registry digest, so containers from it don't start and an extension in it doesn't install. **Settings** > **Organization** shows the signers and the images checked lately.

## Organization reporting

Organization reporting sends a summary of each Quayside to your organization's collector. It's a Labs feature, `org-reporting`, off until someone turns it on in **Settings** > **Labs** or the policy turns it on with `features.org-reporting`. It needs `reporting.endpoint`; without one, Labs says so and it can't be turned on.

Each report is an OpenTelemetry metrics export, OTLP over HTTP as JSON. It goes to the endpoint as written, or to `/v1/metrics` there when the endpoint is a host alone. The first goes 2 minutes after Quayside starts and the next every `reporting.interval` minutes, or 15 minutes after one that failed. Reports go through the proxy in **Settings** > **Network**, with the headers in `reporting.headers`.

| Metric | What it counts |
|---|---|
| `quayside.engine.info` | Each engine Quayside found, with its state, its versions and whether it's in use |
| `quayside.containers` | Running and stopped containers on the engine in use |
| `quayside.images`, `quayside.volumes`, `quayside.apps` | Images, volumes and Compose apps on the engine in use |
| `quayside.policy.exceptions` | Images from registries `registries.allow` leaves out, running containers not verified as signed, and policy keys Quayside skipped |
| `quayside.image.vulnerabilities` | Known vulnerabilities in each scanned image, by severity |
| `quayside.image.vulnerabilities.fixable` | Vulnerabilities with a fixed version, in each scanned image |

The report's resource also carries Quayside's version, the OS and processor, the Labs features turned on, whether a policy is in effect, and a random ID for this install. Images are named by digest. This computer's name, the user name and image names go only when `reporting.includeNames` is `true`.

::shot settings-organization | Settings > Organization: the allowed registries with Check an image, the signers cosign checks for, and reporting with what it sent

**Settings** > **Organization** shows where reports go and when the next one does, **Send Now**, **Preview Next Report**, and the last 10 reports, each opening to its body exactly as it went. Header values are never kept.

## Tool downloads from a mirror

`tools.mirror` sends the downloads Quayside makes for its own tools to an internal server: the docker CLI, Compose and Buildx, cosign, k3d, Helm, kubectl, k3s, Trivy and Grype. Quayside asks the mirror for the same path under the original host, so `https://github.com/sigstore/cosign/releases/download/v3.1.7/cosign-windows-amd64.exe` comes from `https://tools.contoso.com/quayside/github.com/sigstore/cosign/releases/download/v3.1.7/cosign-windows-amd64.exe`. Each download is still checked against the checksum Quayside ships with. Images still come from their registries; `registries.mirrors` covers those.

## Signed offline bundles

`bundles.publicKey` names the Ed25519 public key [offline bundles](/docs/offline) must be signed with: the full path of a `.pem` or `.pub` file, or the key itself in PEM. With it set, **Install from Offline Bundle…** and `quayside bundle install` check the signature over the bundle's manifest before they read anything else in the bundle. They refuse a bundle that isn't signed, is signed with another key, or changed after it was signed. The manifest holds every file's SHA-256, so the signature covers the whole bundle. **Settings** > **Organization** shows the key by its path or its fingerprint.

Make a key pair with `quayside bundle key <folder>`, which writes `quayside-bundle.key` and `quayside-bundle.pub`, or with OpenSSL:

```bash
openssl genpkey -algorithm ed25519 -out quayside-bundle.key
openssl pkey -in quayside-bundle.key -pubout -out quayside-bundle.pub
```

Deploy the `.pub` file with the policy, and keep the `.key` file on the computer that makes bundles. **Sign with a Key…** in **Create Offline Bundle…**, or `quayside bundle create <file> --sign quayside-bundle.key`, signs with it. Where the policy names a key, Quayside won't sign with any other, so a bundle made on one managed computer installs on the rest.

::shot offline-bundle-sign | Create an Offline Bundle signing with quayside-bundle.key, under a policy that names the key bundles are signed with

## Templates for IT

**Export Templates…** in **Settings** > **Organization** writes a template for every key into a folder, and `quayside policy templates <folder>` writes the same:

| File | For |
|---|---|
| `Quayside.admx` and `en-US\Quayside.adml` | Group Policy. Copy them to `C:\Windows\PolicyDefinitions`, or your domain's central store, or import them in Intune as an imported administrative template |
| `Quayside.mobileconfig` | A macOS configuration profile with every key, to edit and deploy with your MDM |
| `policy.json` | The Linux policy file, `/etc/quayside/policy.json`, with every key |
| `QuaysidePolicy.wxs` | The WiX fragment the Windows MSI includes |
| `msi-properties.md` | The MSI's properties |

### MSI properties

The Windows MSI takes a property for each key and writes it under `HKLM\SOFTWARE\Policies\Quayside` as it installs:

```powershell
msiexec /i Quayside_x64_en-US.msi /qn QUAYSIDE_UPDATES_CHANNEL=stable QUAYSIDE_REGISTRIES_ALLOW="mcr.microsoft.com,*.azurecr.io" QUAYSIDE_REPORTING_ENDPOINT=https://collector.contoso.com
```

A property is named after its key, so `registries.allow` is `QUAYSIDE_REGISTRIES_ALLOW` and `settings.theme` is `QUAYSIDE_SETTING_THEME`; `msi-properties.md` lists them all. A list is one string with commas. `QUAYSIDE_POLICY` takes the whole policy as JSON. Uninstalling removes what the MSI wrote.

## Windows: registry keys from Group Policy or Intune

Write the values under `HKLM\SOFTWARE\Policies\Quayside`, one subkey per section. This `.reg` file locks the update channel, starts new installs in the dark theme and limits AI to GitHub Copilot:

```reg
Windows Registry Editor Version 5.00

[HKEY_LOCAL_MACHINE\SOFTWARE\Policies\Quayside\Updates]
"Channel"="stable"

[HKEY_LOCAL_MACHINE\SOFTWARE\Policies\Quayside\Settings\theme]
"Value"="dark"
"Locked"=dword:00000000

[HKEY_LOCAL_MACHINE\SOFTWARE\Policies\Quayside\AI]
"AllowedProviders"=hex(7):63,00,6f,00,70,00,69,00,6c,00,6f,00,74,00,00,00,00,00
```

A value under `Settings` locks the setting; a subkey with `Value` and `Locked` sets it the other way. A list is a multi-string value (`REG_MULTI_SZ`), or one string with commas. The whole policy can also be one string value named `Policy` that holds the JSON; values beside it win over it.

The same in PowerShell, run as an administrator:

```powershell
$policy = "HKLM:\SOFTWARE\Policies\Quayside"
New-Item -Path "$policy\Updates", "$policy\Settings\theme", "$policy\AI" -Force | Out-Null
Set-ItemProperty -Path "$policy\Updates" -Name Channel -Value stable
Set-ItemProperty -Path "$policy\Settings\theme" -Name Value -Value dark
Set-ItemProperty -Path "$policy\Settings\theme" -Name Locked -Value 0 -Type DWord
New-ItemProperty -Path "$policy\AI" -Name AllowedProviders -Value @("copilot") -PropertyType MultiString -Force | Out-Null
```

With Group Policy, add the same values under **Computer Configuration** > **Preferences** > **Windows Settings** > **Registry**. With Intune, deploy the script as a platform script under **Devices** > **Scripts and remediations**.

To send Quayside through your proxy and have it trust the certificate your proxy signs HTTPS with:

```powershell
New-Item -Path "$policy\Network" -Force | Out-Null
Set-ItemProperty -Path "$policy\Network" -Name Mode -Value manual
Set-ItemProperty -Path "$policy\Network" -Name HttpProxy -Value "http://proxy.contoso.com:8080"
Set-ItemProperty -Path "$policy\Network" -Name Bypass -Value ".contoso.com, 10.0.0.0/8, <local>"
New-ItemProperty -Path "$policy\Network" -Name Certificates -Value @("C:\ProgramData\Contoso\inspection-root.cer") -PropertyType MultiString -Force | Out-Null
Set-ItemProperty -Path "$policy\Network" -Name ContainerCertificates -Value 1 -Type DWord
```

The last line has new containers trust those certificates too.

To have Docker Hub pulls try your Harbor's pull-through project, then Google's mirror, before Docker Hub itself:

```powershell
New-Item -Path "$policy\Registries\Mirrors" -Force | Out-Null
New-ItemProperty -Path "$policy\Registries\Mirrors" -Name "docker.io" -Value @("https://harbor.contoso.com/dockerhub-proxy", "https://mirror.gcr.io") -PropertyType MultiString -Force | Out-Null
```

Each value under `Registries\Mirrors` is named for a registry and lists its mirrors in the order to try them.

To allow only Microsoft's registry, your Azure registries and your GitHub organization's packages, and send a report every hour:

```powershell
New-Item -Path "$policy\Registries", "$policy\Reporting", "$policy\Features" -Force | Out-Null
New-ItemProperty -Path "$policy\Registries" -Name Allow -Value @("mcr.microsoft.com", "*.azurecr.io", "ghcr.io/contoso") -PropertyType MultiString -Force | Out-Null
Set-ItemProperty -Path "$policy\Reporting" -Name Endpoint -Value "https://collector.contoso.com"
Set-ItemProperty -Path "$policy\Features" -Name "org-reporting" -Value 1 -Type DWord
```

The last line turns organization reporting on and holds it there.

## macOS: a configuration profile

Quayside reads the managed preferences for the `dev.quayside.app` domain. A profile your MDM installs puts the keys in place; a device profile applies to every user, and a user profile to one:

```xml
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>PayloadContent</key>
  <array>
    <dict>
      <key>PayloadType</key>
      <string>dev.quayside.app</string>
      <key>PayloadIdentifier</key>
      <string>com.contoso.quayside.policy</string>
      <key>PayloadUUID</key>
      <string>6F2D1C7E-3B1A-4E7C-9A51-2C0D8B9E4F10</string>
      <key>PayloadVersion</key>
      <integer>1</integer>
      <key>updates</key>
      <dict>
        <key>channel</key>
        <string>stable</string>
      </dict>
      <key>ai</key>
      <dict>
        <key>allowedProviders</key>
        <array>
          <string>copilot</string>
        </array>
      </dict>
    </dict>
  </array>
  <key>PayloadDisplayName</key>
  <string>Quayside</string>
  <key>PayloadIdentifier</key>
  <string>com.contoso.quayside</string>
  <key>PayloadType</key>
  <string>Configuration</string>
  <key>PayloadUUID</key>
  <string>0C8B3A52-7D41-4C4B-9C0E-5E1F2A3B4C5D</string>
  <key>PayloadVersion</key>
  <integer>1</integer>
</dict>
</plist>
```

Use your own identifiers and UUIDs. Quayside ignores the profile's `Payload` keys.

## Linux: a file

Put the policy in `/etc/quayside/policy.json`, owned by root and readable by everyone:

```json
{
  "version": 1,
  "updates": { "channel": "stable", "mode": "notify" },
  "settings": {
    "theme": { "value": "dark", "locked": false },
    "closeToTray": true
  },
  "ai": { "allowedProviders": ["copilot", "local"] },
  "mcp": { "enabled": false },
  "network": {
    "mode": "manual",
    "httpProxy": "http://proxy.contoso.com:8080",
    "bypass": [".contoso.com", "10.0.0.0/8", "<local>"],
    "certificates": ["/usr/local/share/ca-certificates/contoso-inspection-root.crt"],
    "containerCertificates": true
  },
  "registries": {
    "mirrors": { "docker.io": ["https://harbor.contoso.com/dockerhub-proxy"] },
    "allow": ["mcr.microsoft.com", "*.azurecr.io", "ghcr.io/contoso", "docker.io/library"]
  },
  "reporting": { "endpoint": "https://collector.contoso.com", "interval": 120 }
}
```

## Try a policy

Save a policy as JSON and start Quayside with `QUAYSIDE_POLICY_FILE` naming it:

```powershell
$env:QUAYSIDE_POLICY_FILE = "$HOME\Desktop\policy.json"
& "$env:LOCALAPPDATA\Quayside\quayside.exe"
```

Then open **Settings** > **About** > **View Policy** to see what applies and anything skipped. The file comes after every place above, so on a managed computer it only fills in keys the organization left unset.
