---
title: Terms of use
description: The license Quayside comes under, what it doesn't promise, and your responsibilities for the engines, registries, extensions and AI providers you use with it.
share: Free and open source under the MIT license
---

Quayside is free, open-source software by David Pine, released under the [MIT license](https://github.com/IEvangelist/quayside/blob/main/LICENSE). Using Quayside or this website means you accept these terms. Last updated December 21, 2026.

## License

The MIT license lets you use, copy, change and share Quayside, including for work, as long as you keep its copyright and license notice. If these terms and the license disagree, the license wins.

Quayside includes open-source components under their own licenses. Tools it downloads for you, such as Trivy, Grype, Syft, `kubectl` and the AI runtime, come under their makers' licenses.

## No warranty

Quayside is provided "as is", without warranty of any kind. It runs commands against your container engine, and some of them, such as removing containers, images and volumes or pruning, delete data that can't be recovered. Keep backups of anything you can't lose. To the extent the law allows, David Pine and Quayside's contributors aren't liable for any loss or damage that comes from using it.

## Your responsibilities

You're responsible for what you run, pull, push and deploy with Quayside, and for following the terms of each service you use with it:

| You use | Under the terms of |
|---|---|
| A container engine | Its maker, such as Microsoft for WSL, Docker or the Podman project |
| A registry | The registry, such as Docker Hub, GitHub or your cloud provider |
| An extension | Its publisher. Extensions are third-party software that runs in containers on your PC |
| An AI provider | The provider you choose. Requests to GitHub Copilot count toward your Copilot plan, and paid APIs bill your account |
| A deployment target | The cloud or cluster you deploy to |

Check what the assistant proposes before you approve it. AI answers can be wrong, and an approved change runs like one you made yourself.

## Trademarks

Docker, Podman, WSL, Kubernetes, GitHub Copilot and other names belong to their owners. Their use here describes what Quayside works with and doesn't mean they endorse it.

## Privacy

The [privacy policy](/docs/privacy) lists what Quayside keeps on your PC and which services it contacts.

## Changes and contact

These terms can change with new versions of Quayside. Every change is in the [page's history](https://github.com/IEvangelist/quayside/commits/main/website/content/docs/terms.md) on GitHub. Ask questions in a [GitHub issue](https://github.com/IEvangelist/quayside/issues).
