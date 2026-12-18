# Backlog

Ideas and committed-but-not-started work, grouped by theme. Each item says what it is, why it matters, and where the idea came from. Nothing here is scheduled until it moves into active work.

## Theme: Image craft (inspect, optimize, compare)

Quayside today leans toward running apps and services: containers, Compose apps, logs, terminals. Peers asked for the other half of the job, which is building images well: seeing exactly what's inside, finding waste, and comparing versions. Three tools set the bar:

- **[Dive](https://github.com/wagoodman/dive)** (Go, terminal UI): walks an image layer by layer, shows each layer's file tree with added, modified and removed files, and scores efficiency (wasted space from files that later layers overwrite or delete). It has a CI mode that fails builds under a threshold.
- **[Dredge](https://github.com/mthalman/dredge)** (.NET, CLI and terminal UI): inspects images in a registry **without pulling them** (or local ones via `docker://`). It covers layers, cumulative files, file history, installed packages, OS release info, wasted space, and tag-to-tag comparisons (semantic, by layer, or in a diff tool). It also handles manifests, tags and OCI referrers, and exports HTML reports.
- **[Registry Explorer](https://oci.dag.dev/)** (web): browses a registry's repositories, tags, indexes and manifests as clickable JSON, lists and reads files inside layers, and follows referrers such as signatures, SBOMs and attestations.

### Inspect (new panel)
A first-class way to look inside any image, local or remote, without running it.
- **Layers:** each layer with its size, the instruction that made it (history `created_by`), and its digest.
- **Files:** each layer's own files, or the merged filesystem up to that layer, with added, modified and removed markers, like Dive. File previews reuse the existing file explorer and preview: text, images, hex and markdown. Files can be saved out.
- **Works on images, not just containers:** for local images via the engine's `save`; for remote images straight from the registry API, so nothing is pulled (like Dredge and Registry Explorer).
- **Where it lives:** an Inspect tab on image detail, plus an entry point from Explore for remote tags.

### Efficiency and waste
- An efficiency score and wasted bytes per image, with the files responsible (duplicated across layers, or deleted after being added).
- The largest files and directories, and the biggest layers.
- After a build: an efficiency card on the build result, comparing it to the previous build of the same tag.
- Suggestions grounded in what was found, like cleaning the package cache in the same `RUN`, moving to a multi-stage build, or adding a `.dockerignore` entry. Each one points at the files involved.
- Stretch: "tree shaking", meaning files the app never touches at runtime, as in [mint/slim](https://github.com/mintoolkit/mint). This needs runtime tracing, so it's an exploration, not a commitment.

### Compare
- Two tags or two digests side by side, starting with a semantic view: base OS, packages added, removed or changed, env, entrypoint, user, exposed ports and labels.
- Then a layer diff, and a file diff that opens either the built-in viewer or an external diff tool.
- From Builds: "compare with the previous build".

### Registry browsing without pulling
- For any reference, show the index (platforms), the manifest and the config, with clickable digests. Resolve a tag to its digest per platform.
- List a repository's tags with sizes and dates. Show referrers (signatures, SBOMs, attestations) and read them.
- Extends Explore, which today lists tags but not what's inside them.

### Packages and SBOM
- Installed OS packages and language packages per image, plus OS release details.
- Generate an SBOM (CycloneDX or SPDX), for example with [Syft](https://github.com/anchore/syft), which pairs with Grype. Scans can then reuse the SBOM instead of re-reading the image.

### How to build it
- **Native first:** read layers and manifests in Rust, from the engine's image archive or the registry HTTP API (the registry client and auth already exist). The UI then stays fast, accessible and consistent with the rest of Quayside.
- **Optional hand-off:** "Open in Dive" or "Open in Dredge" for people who already use those tools, with an optional verified download like the scanners. Don't make them a dependency.
- **Verify** against Dive and Dredge output on the same images (layer sizes, file sets, waste) before trusting the numbers.

## Distribution and updates

- **Windows distribution: shipped.** NSIS and MSI installers for x64 and ARM64, signed updates, Stable and Preview channels (see docs/releasing.md). Still to do: finish Authenticode signing (Azure Artifact Signing is set up; waiting on identity validation, see docs/releasing.md), and an SBOM per release.
- **macOS and Linux distribution** (with the ports below): a notarized universal DMG, then AppImage, deb and rpm, with install, upgrade and uninstall checked on each OS.
- **Self-update: shipped** for Windows. Automatic, Notify Me or Manual; an update dialog with notes and progress; restarts wait for running jobs; history in About.

## Platform and compatibility

On hold until after distribution; we'll come back to these.

- **macOS and Linux ports:**
  - Engine detection: docker contexts, native dockerd, rootless Podman.
  - `cfg(target_os)` modules for platform differences.
  - Window chrome: the macOS overlay title bar with traffic lights, and Linux decorations.
  - Input and fonts: the Cmd modifier map and per-OS fonts.
  - A CI matrix on all three OSes.
- **CLI, Compose and builds qualification:** test unmodified clients on each supported engine context, and validate Compose, BuildKit and Buildx behavior.
- **Kubernetes and extensions:** integrate and validate local Kubernetes and the supported Docker Extensions SDK surface.
- **Engine testing:** verify Podman and Docker Engine end to end the way WSL Containers was (Podman's installer creates a VM, so it needs a go-ahead first).
