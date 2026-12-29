---
title: Offline bundles
description: Carry Quayside's tools, the scanners and their vulnerability databases, Kubernetes and the helper images to a computer without internet, in one zip with a manifest and checksums.
share: Quayside on a computer without internet
---

Quayside downloads some of what it runs the first time it needs it: the docker CLI, the scanners and their vulnerability databases, cosign, Kubernetes' tools, and small helper images. A computer without internet can't. An offline bundle carries them there: make it on a computer that has internet, then install it on the one that doesn't.

::shot offline-bundle | Install from an Offline Bundle: each part of the bundle with its size and where it goes, before anything is written

## Parts of a bundle

| Part | What's in it |
|---|---|
| Docker CLI | The docker CLI with Compose and Buildx, for Quayside's [Docker API](/docs/docker-api) |
| Scanners | [Trivy and Grype](/docs/security). Quayside installs them on Windows only; elsewhere, install them with your package manager |
| Vulnerability databases | What Trivy and Grype check images against, as of the day the bundle was made |
| Kubernetes | k3s, k3d, Helm and kubectl, and the images [Quayside's cluster](/docs/kubernetes#quaysides-cluster) runs |
| cosign | For [signed images](/docs/managed-settings#signed-images) and [image updates](/docs/images#check-for-updates) |
| Helper images | BusyBox and the other images Quayside runs to look inside containers and networks |
| Template images | Every image the [templates](/docs/templates) launch. It's the one part that isn't chosen to start with |

Tools, programs and the scanners are the versions this Quayside pins, images go in at the digests it pins, and a bundle is for one OS and processor: the computer that makes it.

## Create a bundle

1. In **Settings** > **Organization**, choose **Create Offline Bundle…**.
2. Choose the parts. A part that can't go in, such as the scanners on a Mac, says why.
3. To sign the bundle, choose **Sign with a Key…** and the private key.
4. Choose **Create Bundle…** and where to save the zip.

Quayside downloads each part, checks it against its checksum and writes the zip, with a `manifest.json` listing every part, its SHA-256 and, for an image, its digest, and a `SHA256SUMS` file. It runs in **Activity**, so you can keep working. Images come from their registries as OCI archives, and an image from a registry your organization's `registries.allow` leaves out stays out, with the reason. When the policy names `tools.mirror`, downloads come from that mirror.

A signed bundle also holds `manifest.json.sig`, an Ed25519 signature over the manifest made with your private key. The manifest lists every file's SHA-256, so the signature covers them all. Where your organization's policy names the key bundles are signed with (`bundles.publicKey`), the dialog says so, and Quayside won't sign with another key. [Signed offline bundles](/docs/managed-settings#signed-offline-bundles) says how to make a key pair.

From a terminal, `quayside bundle create <file>` makes the same zip; `--include` chooses the parts, such as `--include cosign,helpers`, and `--sign <key>` signs it. `quayside bundle key <folder>` makes a key pair.

## Install a bundle

1. Copy the zip to the computer without internet.
2. In **Settings** > **Organization**, choose **Install from Offline Bundle…**, then **Choose Bundle…**.
3. Read whether it's signed, what it holds and where each part goes, then choose **Install**.

::shot offline-bundle-verified | A bundle signed with the key the organization's policy names, checked before anything else in it was read

| The review says | What it means |
|---|---|
| **Signed with your organization's key** | The signature checks out with the key the policy names. Quayside checked it before reading anything else in the bundle |
| **Signed** | The signature checks out with the key the bundle names, shown by its SHA-256 fingerprint. No policy says which key to expect, so compare the fingerprint with the one whoever made the bundle gives you |
| **Not signed** | The checksums show each file matches the manifest, but nothing shows who wrote the manifest. Install it only if it came from someone you trust |

Where the policy names a key, a bundle that isn't signed with it installs nothing. A bundle whose signature doesn't match its manifest installs nothing anywhere.

Quayside checks every file against the checksum in the manifest before it writes anything, so a bundle changed after it was made installs nothing and names the file that differs. Tools and scanners must be the builds this Quayside pins. Each image archive must hold the image the manifest records, under its own name and no other. An image under a name Quayside runs itself, such as `busybox:1.37` or a template's image, must be the one Quayside pins; Quayside takes a name it runs without a pin, such as `alpine:latest`, only from its registry. Each part goes where Quayside decides from what the part is, never from the paths inside the zip, and only into Quayside's own folder. The docker CLI is kept for **Get the docker CLI** in **Settings** > **Docker API**, since putting its plugins in place would write to your Docker folder.

Images load into the engine in use. Quayside then checks the engine loaded the bundle's image under its own name; if it loaded something else, Quayside removes it and marks the image **Refused**. Without a running engine, images wait in Quayside's folder: **Load Images** in **Settings** > **Organization** loads them once one runs, with the same checks. On Docker Engine's classic image store, an image pinned by digest may not answer to its digest after it's loaded; Podman and the containerd image store keep it.

From a terminal, `quayside bundle show <file>` lists what a bundle holds and whether it's signed without installing it, and `quayside bundle install <file>` installs it.

## Scanners and their databases

After a bundle installs the vulnerability databases, Trivy and Grype scan with them and don't try to update them, so scans work offline. The findings are as current as the bundle. To scan with fresh databases, install a newer bundle, or choose **Let Scanners Update** in **Settings** > **Organization** on a computer that can reach the internet.
