---
title: Managed settings
description: Lock or preset Quayside's settings, Labs features, updates, proxy, certificates, registry mirrors, AI providers and MCP server for everyone in your organization, with Group Policy, Intune, a macOS configuration profile or a file on Linux.
share: Quayside settings your organization sets
---

An organization can set parts of Quayside on every computer it manages: lock a setting such as the update channel, start new installs from a value people can still change, turn [Labs](/docs/labs) features on or off, set the proxy, the certificates Quayside trusts and the registry mirrors it uses, limit the AI providers people can choose, and turn the MCP server on or off. Quayside reads the policy when it starts. The policy never leaves the computer.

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

Each `network` key but `certificates` locks its value. Give it as `{ "value": ..., "locked": false }` to set where Quayside starts until someone saves their own network settings. Quayside always trusts the policy's certificates: Settings > Network lists each one with "Added by your organization", and it can't be removed there. A certificate file that can't be read is skipped and logged, and the rest still apply. The two container switches pass the proxy and the trusted certificates to containers made after they turn on; [New containers](/docs/network-settings#new-containers) says what containers get.

`registries.mirrors` locks the mirrors of each registry it names, in its order, and leaves other registries to the person. Give it as `{ "value": { ... }, "locked": false }` to set where Quayside starts until someone saves their own mirrors. Quayside's own registry reads use the mirrors at once, and engines get them from **Apply…** under **Mirrors in engines** in Settings > Registries. A mirror's address can't hold a sign-in, since engines refuse one there: sign in to the mirror as to any registry.

Quayside also reads these keys and shows them in **View Policy**, but doesn't act on them yet:

| Key | Value |
|---|---|
| `registries.allow` | A list of registries, such as `mcr.microsoft.com`, `*.azurecr.io` or `ghcr.io/contoso` |
| `registries.requireSigned` | `true`, or a list of signer identities |
| `tools.mirror` | An `https://` URL to download tools from |
| `reporting.endpoint` | An `https://` URL of your organization's collector |
| `reporting.headers` | Header names and values to send with each report |
| `reporting.interval` | Minutes between reports, from 5 to 1440 |

A boolean can be `true` and `false`, `1` and `0`, or a registry DWORD.

### Settings a policy can set

| Name | Values |
|---|---|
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
    "mirrors": { "docker.io": ["https://harbor.contoso.com/dockerhub-proxy"] }
  }
}
```

## Try a policy

Save a policy as JSON and start Quayside with `QUAYSIDE_POLICY_FILE` naming it:

```powershell
$env:QUAYSIDE_POLICY_FILE = "$HOME\Desktop\policy.json"
& "$env:LOCALAPPDATA\Quayside\quayside.exe"
```

Then open **Settings** > **About** > **View Policy** to see what applies and anything skipped. The file comes after every place above, so on a managed computer it only fills in keys the organization left unset.
