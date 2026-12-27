---
title: Network settings
description: Proxies, proxy auto-config scripts, a proxy sign-in and added certificates for Quayside and the tools it runs, with a test that says what's wrong and how to fix it.
share: Proxies and company certificates, set once for Quayside and its tools
---

Quayside connects to container registries, GitHub and its update feed. On a company network those connections often have to go through a proxy, and some networks also inspect HTTPS, signing it again with the company's own certificate authority. **Settings** > **Network** sets both up once, for Quayside and for the tools it runs. Your organization can set them for you through [managed settings](/docs/managed-settings); what it locks shows a lock and "Set by your organization".

::shot settings-network | Settings > Network with a manual proxy, its sign-in, the connection test and two added certificates

## Choose a proxy mode

| Mode | Quayside connects |
|---|---|
| **System** (default) | Through the proxy your operating system's settings name. When `HTTP_PROXY`, `HTTPS_PROXY` or `ALL_PROXY` is set, Quayside follows those variables instead, as it did before these settings existed |
| **Manual** | Through the HTTP and HTTPS proxies you enter, except for the addresses under **Skip the proxy for** |
| **PAC Script** | Through whichever proxy the proxy auto-config script at the address you enter picks for each connection, as a browser does. Windows and macOS only |
| **Off** | Directly, whatever the system or the proxy variables say |

Addresses on your computer (`localhost`, `127.0.0.1` and `::1`) always connect directly, so the Aspire dashboard, a registry on your computer and a local AI model work in every mode.

Under the modes, a line says how Docker Hub, GitHub Container Registry and Quayside's updates connect right now, such as "Docker Hub and GitHub Container Registry connect through proxy.contoso.com:8080."

Manual and PAC Script save when you press **Save Proxy** or <kbd>Enter</kbd>. System and Off save as soon as you choose them.

### Skip the proxy for

The list takes host names, domains and networks, separated by commas, spaces or new lines:

| Entry | Skips the proxy for |
|---|---|
| `build01` | That host |
| `contoso.com`, `.contoso.com` or `*.contoso.com` | `contoso.com` and every name under it |
| `10.0.0.0/8`, `10.*` or `192.168.1.20` | That network or address |
| `example.com:8443` | That host on that port only |
| `<local>` | Names without a dot, such as `intranet` |
| `*` | Everything |

### System mode on each platform

On Windows, Quayside reads the proxy settings in Windows Settings under **Network & internet**, including **Automatically detect settings** and **Use setup script**, through WinHTTP.

On macOS, Quayside reads the proxies in your network's settings, including automatic proxy configuration, through CFNetwork.

On Linux, Quayside reads GNOME's proxy settings through `gsettings`, or KDE's from `kioslaverc`. Auto-config scripts aren't supported on Linux yet: when your desktop uses one, Quayside connects directly, and Settings and Diagnostics say so. Choose **Manual** and enter the proxy instead.

Finding the proxy can take a moment when the system has to detect or download a script, so Quayside keeps each answer for five minutes, per address. A lookup that takes longer than two seconds lets that connection go directly, leaves a note in Settings and Diagnostics, and the answer is used as soon as it arrives.

## Sign in to a proxy

For a proxy that asks for a user name and password, **Sign In to Proxy…** saves them, and Quayside sends them with Basic sign-in. The password goes to your system's credential store (Windows Credential Manager, the macOS Keychain or the Secret Service on Linux), never to Quayside's settings file. **Sign Out of Proxy** forgets both.

Quayside's own connections can't do Windows sign-in (NTLM or Kerberos). For a proxy that offers only that, run a local relay such as [Px](https://github.com/genotrance/px), which signs in as you, then choose **Manual** and enter the relay's address. [Behind a corporate proxy](/docs/troubleshooting#behind-a-corporate-proxy) has the steps.

## Test the connection

**Test** finds the proxy for Docker Hub, GitHub Container Registry and Quayside's update feed, then connects to each, and lists every step with how long it took. The verdict says what went wrong and offers the fix:

| The test finds | It offers |
|---|---|
| A proxy that asks for a sign-in | **Sign In to Proxy…** |
| A certificate signed by an authority this computer doesn't trust | **Add This Certificate**, with the certificate's name and fingerprint |
| A proxy that wants Windows sign-in | A link to setting up a relay |
| A proxy that doesn't answer, or a name that doesn't resolve | Which one, and what to check |

While you're changing the Manual or PAC Script fields, the button reads **Test These Settings** and tests what you typed before you save it.

::shot settings-network-test | The test on a network that inspects HTTPS, with Docker Hub failing and the certificate to add

## HTTPS inspection

Some company networks decrypt HTTPS at a proxy and sign it again with their own certificate authority. Quayside checks the certificate Docker Hub's registry presents through your settings. When it doesn't come from a public certificate authority (Mozilla's list, which browsers use too), Settings shows **HTTPS inspection** with the authority's name.

When this computer trusts that authority, connections work. **Add This Certificate** adds it to Quayside's own list as well, so the tools Quayside runs on Linux trust it.

When nothing on this computer trusts it, pulls, Explore and update checks fail with a certificate error. **Add This Certificate** adds the certificate at the top of the chain the network sent. If your IT team gives you the company's root certificate as a file, add that file with **Add Certificate…** instead.

Quayside checks when Settings opens (at most every ten minutes), when a test meets an untrusted certificate, and in [Diagnostics](/docs/diagnostics).

## Add certificates

**Add Certificate…** adds the certificates in a PEM file (`.pem`, `.crt`) or a DER file (`.cer`, `.der`). Quayside trusts them alongside the certificates your system trusts, without changing the system's store. Each one shows its name, who issued it, when it expires and its SHA-256 fingerprint, with a lamp that turns to a warning 30 days before it expires. Quayside refuses a file that holds a private key.

Certificates your organization adds through [managed settings](/docs/managed-settings) are in the same list, marked "Added by your organization". Quayside always trusts them, and they can't be removed here.

## The tools Quayside runs

The `docker`, `kubectl`, `helm`, `trivy`, `grype`, `syft` and `cosign` commands Quayside runs get the same settings through the variables they read, in upper and lower case:

| Variable | Value |
|---|---|
| `HTTP_PROXY`, `HTTPS_PROXY` | The proxy, with the sign-in in it. In System and PAC Script modes, the proxy found for Docker Hub |
| `NO_PROXY` | `localhost`, `127.0.0.1` and `::1`, then **Skip the proxy for** in Manual mode |
| `SSL_CERT_FILE` | `ca-bundle.pem` in Quayside's data folder: the system's certificates plus the added ones. Set only while certificates are added |

In System mode with proxy variables already set, the tools keep them. **Off** removes them.

These tools are written in Go, which reads `SSL_CERT_FILE` only on Linux. On Windows and macOS they trust the system's certificate store, where a company usually installs its root certificate already. Engines and the containers they run have proxy settings of their own, which Quayside doesn't change yet.

## Files and the credential store

| Setting | Kept in |
|---|---|
| The mode, proxies, skip list, script address and proxy user name | `network.json` in Quayside's data folder |
| The proxy password | Your system's credential store |
| Added certificates | `certificates` in Quayside's data folder, one file each, named by fingerprint |
| The tools' bundle | `ca-bundle.pem` in Quayside's data folder |

Certificates are public, so they sit beside the settings rather than in the credential store. [Files Quayside keeps](/docs/install#files-quayside-keeps) says where the data folder is.
