---
title: Explore
description: Search Docker Hub, Quay and Microsoft's registry, list GitHub packages, browse your own signed-in registries, read a repository's README and tags, and look at an image's files, manifests and signatures before pulling.
share: Look inside an image before you pull it
---

Explore searches public registries, and the private ones you sign in to, from inside Quayside, so you can read about a repository, compare its tags and look at its files before you pull anything. Open it from **Explore** in the sidebar or with **Explore Registries** in the command palette. For a quick pull when you already know the name, the Pull an Image dialog on the [Images](/docs/images) page is faster.

::shot explore | Searching Docker Hub for redis, with the official image marked

## Search a registry

Explore has a tab for each registry: **Docker Hub**, **Quay**, **Microsoft** and **GitHub**. The search box has focus when the page opens. Before you type, each registry shows a few popular repositories, such as nginx and postgres on Docker Hub or the .NET SDK on Microsoft's registry. Type two or more characters to search.

Results are cards with the repository's name, its description, and its stars and pulls where the registry reports them. Docker Hub's official images carry a badge. When a search finds nothing, buttons offer to try the same search on the other registries.

::engines Image search in Pull

### GitHub packages

GitHub's registry, `ghcr.io`, has no search, so the **GitHub** tab takes a user or organization name, or one of the examples like `dotnet`, and lists its container packages. Quayside borrows the GitHub CLI's token for this and doesn't store it. If the CLI isn't signed in, or its sign-in lacks the `read:packages` scope, the tab says so and gives the command to run, such as `gh auth login -s read:packages` or `gh auth refresh -s read:packages`.

### Your own registries

The **+** after the tabs adds a registry of your own, such as an Azure container registry, Amazon ECR, Google Artifact Registry, Harbor or a `registry:2` on `localhost:5000`. Pick the provider, type the host, and choose **Add and Sign In** (or **Add Registry** for **Other**, which may not need a sign-in). The new tab stays between runs. Every registry the engine is signed in to also gets a tab, so a sign-in made in Settings shows up here too.

The right end of the tab bar shows the account the selected tab is signed in with: your GitHub picture for GitHub, or the account's initial. Selecting it shows the registry, how you signed in, which engine keeps the token and when a cloud token expires, with **Sign In Again** for cloud tokens, **Registry Settings** and **Sign Out**. With no sign-in, the tab bar has **Sign In…** instead. Microsoft's registry is public and has no sign-in.

::shot explore-account | The account menu on the GitHub tab, with how the sign-in was made and Sign Out

A registry's own tab lists its repositories when it shares them (the `/v2/_catalog` list, which ACR, Artifact Registry, Harbor and `registry:2` have). Type to filter, or type a repository such as `team/app` and choose **Open**. ECR and some others don't share a list, so the tab says so and **Open** is the way in. When the registry wants a sign-in first, the tab says so with a **Sign In…** button. **Remove Tab** takes away a tab you added; tabs that come from a sign-in go away when you sign out.

Reading tags, manifests and files from a registry uses the engine's saved sign-in from Docker's config or credential helper, then the provider's CLI (`gh`, `az`, `aws` or `gcloud`) for registries that have one. Quayside borrows the token for the request and doesn't store it.

With [mirrors](/docs/settings#mirrors) for a registry, Explore reads its tags, manifests and files from the first mirror that has them, then from the registry itself. Search, READMEs and stars come from Docker Hub's website, which mirrors don't copy. When that website can't list a repository's tags, such as while it limits requests, the Tags tab lists them through the mirrors instead.

### Registries your organization leaves out

When your organization's policy [limits registries](/docs/managed-settings#allowed-registries), a registry it leaves out keeps its tab, with a ban mark after the name, and the tab starts with the reason and **See Allowed Registries**, which opens **Settings** > **Organization**. You can still search and read about each image there. Each card the policy leaves out says **Not allowed**, including cards on a registry the policy allows only part of, such as `ghcr.io/contoso`. A repository's page says why too, and its **Pull** and **Run…**, and the tags' **Pull** and **Run…**, stay off. **Browse Files** and **View Manifest** still work, since they don't put the image on an engine.

## A repository

Open a card to see the repository. The header shows the publisher, stars, pulls and last update when the registry shares them, and whether you've already pulled it, with a link to the local image. Its actions are **View on Docker Hub** (or whichever registry it's on), **Browse Files**, **Run…** and **Pull**. **Browse Files** and **Run…** use the `latest` tag; for another tag, use the Tags tab.

The **Overview** tab renders the repository's README. When the registry doesn't share one, the tab says so.

::shot explore-repo | The nginx repository, with its README below the header

## Tags

The **Tags** tab lists the repository's tags with when each was updated, its size and the platforms it's built for, such as `linux/amd64`. Docker Hub reports all of these. Other registries often list only the names, so Quayside reads the size and date of each tag you can see from the registry itself: the size of the layers for this PC's platform (or `linux/amd64`), and the date the image's config says it was built. Reproducible builds stamp 1970-01-01 on purpose, which shows as *Not recorded*. It reads four tags at a time, only as rows scroll into view, and remembers each by digest. Filter the list by tag name. Opening a row pulls that tag, and a row's menu has **Pull**, **Run…**, **Browse Files**, **View Manifest** and **Copy Reference**.

::shot explore-tags | The tags of nginx with their sizes and platforms

With [Windows containers](/docs/engines#windows-containers) turned on, a **Runs Here** column says whether each Windows tag runs on this PC, and how. Docker Hub lists each tag's Windows builds. For other registries, such as Microsoft's, Quayside reads the builds of each tag you can see from the registry, in the same reads as its size and date, and goes by the tag's name, such as `ltsc2022`, until then. A manifest's **Platforms** tab shows each Windows platform's build, such as `10.0.20348.2655`, and whether it runs here.

Pulls from Explore run in [Activity](/docs/activity) with progress for each layer, the same as pulls from the Images page.

## Browse files without pulling

**Browse Files** opens an image's layers and files straight from the registry, without pulling it into the engine. It uses the same layer browser as an image's Layers tab (see [Image details](/docs/image-details)): the build steps on the left, and on the right either **This Layer** or **Everything Up to Here**, with a path filter, **Name** or **Size** order, and a preview for each file.

The header shows the registry, the platform, the number of layers, the compressed download size and the manifest digest. When the tag is built for more than one platform, the platform button switches between them. **View Manifest** opens the tag's manifest (below), and **Pull** pulls the image into the engine.

::shot explore-files | nginx:1.29-alpine's files on Docker Hub, read without pulling it

Browse Files starts on the top layer and shows only that layer's files, so Quayside downloads one layer at a time. A layer up to 64 MB downloads as soon as you select it; for a larger one, Quayside shows the size and waits for **Download Layer**. Each layer is checked against its digest and kept for next time. **Everything Up to Here** needs every layer below the one you're on, so it offers to download them, or **Show This Layer Only**.

The **Efficiency** tab beside **Files** scores the image before you pull it, the same way as an image's [Efficiency tab](/docs/image-details#efficiency). It needs every layer, so it shows the download size and waits for **Download Layers**.

**Compare With…** in the header puts the image beside another one, on your engine or in a registry, to see what differs in their settings, layers and files before you pull (see [Compare with another image](/docs/image-details#compare-with-another-image)).

Private images use the sign-ins Docker already saved (with `docker login` or a credential helper), and the GitHub CLI's sign-in for `ghcr.io`.

::engines Browse the files in a registry image

## Manifests, signatures and attestations

**View Manifest** on a tag (or in Browse Files) shows what the registry says about an image, read straight from it like [Registry Explorer](https://oci.dag.dev/): the index, each platform's manifest, the config, and anything that refers to them. It reads OCI indexes and manifests and Docker's manifest lists and v2 manifests. The header names the kind of document, how many platforms or layers it has and their compressed size, and **Verified** once Quayside has checked that the SHA-256 of what the registry sent matches its digest. Every document and blob is checked this way; one that doesn't match is discarded. Fact tiles show the digest (with a copy button), the media type, and the creation date, source and revision when the image is labeled with them.

The **Platforms** tab (for an index or manifest list) resolves the tag to a digest for each platform, each with a copy button. A platform with BuildKit attestations (its SBOM and provenance) says how many. For a single manifest, the **Layers** tab lists the config and each layer with its digest, type and size; the config opens as JSON, and a layer opens in Browse Files.

The **Referrers** tab lists the signatures, SBOMs and attestations that point at the document, with their artifact type and date. Quayside asks the registry's referrers API (OCI 1.1), following every page of its answer, and, when the registry has none, reads the `sha256-<digest>` tag the OCI spec uses instead. It also finds cosign's `.sig`, `.att` and `.sbom` tags and BuildKit's attestations in the image's index. Open one to read its manifest, then its payload: in-toto attestations and sigstore bundles also show their decoded statement. Quayside lists signatures but doesn't check them against a key or identity; `cosign verify` and `notation verify` do that.

The **JSON** tab shows the document as the registry sent it, indented and highlighted. Every digest in it is a link: a platform's to its manifest, the config's to the config, and a layer's to its files.

Reading a tag asks the registry for its digest first (a HEAD request, which Docker Hub doesn't count against its pull limit) and reads the document by digest only if Quayside hasn't already. Documents are kept in memory by digest while Quayside runs, so going back and forth costs nothing. It works anonymously for Docker Hub, GitHub's registry and Microsoft's, and with the same saved sign-ins as Browse Files for private images.
