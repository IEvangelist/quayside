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

Tools and programs are the versions this Quayside pins, and a bundle is for one OS and processor: the computer that makes it.

## Create a bundle

1. In **Settings** > **Organization**, choose **Create Offline Bundle…**.
2. Choose the parts. A part that can't go in, such as the scanners on a Mac, says why.
3. Choose **Create Bundle…** and where to save the zip.

Quayside downloads each part, checks it against its checksum and writes the zip, with a `manifest.json` listing every part and a `SHA256SUMS` file. It runs in **Activity**, so you can keep working. Images come from their registries as OCI archives, and an image from a registry your organization's `registries.allow` leaves out stays out, with the reason. When the policy names `tools.mirror`, downloads come from that mirror.

From a terminal, `quayside bundle create <file>` makes the same zip; `--include` chooses the parts, such as `--include cosign,helpers`.

## Install a bundle

1. Copy the zip to the computer without internet.
2. In **Settings** > **Organization**, choose **Install from Offline Bundle…**, then **Choose Bundle…**.
3. Read what it holds and where each part goes, then choose **Install**.

Quayside checks every file against the checksum in the manifest before it writes anything, so a bundle changed after it was made installs nothing and names the file that differs. Tools must be the builds this Quayside pins. Each part goes where Quayside decides from what the part is, never from the paths inside the zip, and only into Quayside's own folder. The docker CLI is kept for **Get the docker CLI** in **Settings** > **Docker API**, since putting its plugins in place would write to your Docker folder.

Images load into the engine in use. Without a running engine they wait in Quayside's folder: **Load Images** in **Settings** > **Organization** loads them once one runs. On Docker Engine's classic image store, an image pinned by digest may not answer to its digest after it's loaded; Podman and the containerd image store keep it.

From a terminal, `quayside bundle show <file>` lists what a bundle holds without installing it, and `quayside bundle install <file>` installs it.

## Scanners and their databases

After a bundle installs the vulnerability databases, Trivy and Grype scan with them and don't try to update them, so scans work offline. The findings are as current as the bundle. To scan with fresh databases, install a newer bundle, or choose **Let Scanners Update** in **Settings** > **Organization** on a computer that can reach the internet.
