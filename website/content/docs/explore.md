---
title: Explore
description: Search Docker Hub, Quay and Microsoft's registry, list GitHub packages, read a repository's README and tags, and browse an image's files before pulling.
share: Look inside an image before you pull it
---

Explore searches public registries from inside Quayside, so you can read about a repository, compare its tags and look at its files before you pull anything. Open it from **Explore** in the sidebar or with **Explore Registries** in the command palette. For a quick pull when you already know the name, the Pull an Image dialog on the [Images](/docs/images) page is faster.

::shot explore | Searching Docker Hub for redis, with the official image marked

## Search a registry

Explore has a tab for each registry: **Docker Hub**, **Quay**, **Microsoft** and **GitHub**. The search box has focus when the page opens. Before you type, each registry shows a few popular repositories, such as nginx and postgres on Docker Hub or the .NET SDK on Microsoft's registry. Type two or more characters to search.

Results are cards with the repository's name, its description, and its stars and pulls where the registry reports them. Docker Hub's official images carry a badge. When a search finds nothing, buttons offer to try the same search on the other registries.

::engines Image search in Pull

### GitHub packages

GitHub's registry, `ghcr.io`, has no search, so the **GitHub** tab takes a user or organization name, or one of the examples like `dotnet`, and lists its container packages. Quayside borrows the GitHub CLI's token for this and doesn't store it. If the CLI isn't signed in, or its sign-in lacks the `read:packages` scope, the tab says so and gives the command to run, such as `gh auth login -s read:packages` or `gh auth refresh -s read:packages`.

## A repository

Open a card to see the repository. The header shows the publisher, stars, pulls and last update when the registry shares them, and whether you've already pulled it, with a link to the local image. Its actions are **View on Docker Hub** (or whichever registry it's on), **Browse Files**, **Run…** and **Pull**. **Browse Files** and **Run…** use the `latest` tag; for another tag, use the Tags tab.

The **Overview** tab renders the repository's README. When the registry doesn't share one, the tab says so.

::shot explore-repo | The nginx repository, with its README below the header

## Tags

The **Tags** tab lists the repository's tags with when each was updated, its size and the platforms it's built for, such as `linux/amd64`. Docker Hub reports all of these; other registries may only list the names. Filter the list by tag name. Opening a row pulls that tag, and a row's menu has **Pull**, **Run…**, **Browse Files** and **Copy Reference**.

::shot explore-tags | The tags of nginx with their sizes and platforms

Pulls from Explore run in [Activity](/docs/activity) with progress for each layer, the same as pulls from the Images page.

## Browse files without pulling

**Browse Files** opens an image's layers and files straight from the registry, without pulling it into the engine. It uses the same layer browser as an image's Layers tab (see [Image details](/docs/image-details)): the build steps on the left, and on the right either **This Layer** or **Everything Up to Here**, with a path filter, **Name** or **Size** order, and a preview for each file.

The header shows the registry, the platform, the number of layers, the compressed download size and the manifest digest. When the tag is built for more than one platform, the platform button switches between them. **Pull** pulls the image into the engine.

::shot explore-files | nginx:1.29-alpine's files on Docker Hub, read without pulling it

Browse Files starts on the top layer and shows only that layer's files, so Quayside downloads one layer at a time. A layer up to 64 MB downloads as soon as you select it; for a larger one, Quayside shows the size and waits for **Download Layer**. Each layer is checked against its digest and kept for next time. **Everything Up to Here** needs every layer below the one you're on, so it offers to download them, or **Show This Layer Only**.

The **Efficiency** tab beside **Files** scores the image before you pull it, the same way as an image's [Efficiency tab](/docs/image-details#efficiency). It needs every layer, so it shows the download size and waits for **Download Layers**.

**Compare With…** in the header puts the image beside another one, on your engine or in a registry, to see what differs in their settings, layers and files before you pull (see [Compare with another image](/docs/image-details#compare-with-another-image)).

Private images use the sign-ins Docker already saved (with `docker login` or a credential helper), and the GitHub CLI's sign-in for `ghcr.io`.

::engines Browse the files in a registry image
