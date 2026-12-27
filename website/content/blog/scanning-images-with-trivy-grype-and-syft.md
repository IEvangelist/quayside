---
title: Scanning images with Trivy, Grype and Syft
description: How Quayside downloads Trivy, Grype and Syft, runs all three on your PC and joins what the scanners find into one vulnerability report for each image.
share: Trivy, Grype and Syft, one report per image
date: 2026-12-26
author: David Pine
tags: Security, Trivy, Grype, Syft, SBOM
cover: security
---

Quayside scans each of your images with Trivy and Grype and joins their findings into one report, and Syft lists every package in the image and writes its SBOM. All three are free and open source, and they run on your PC. Your images never leave it, and you don't need an account with Aqua Security or Anchore.

This post covers the tools, how Quayside gets them onto your machine, and what happens between pressing **Scan All** and reading a report.

## Three tools from two makers

| Tool | Maker | What it does in Quayside |
|---|---|---|
| Trivy | Aqua Security | Finds known vulnerabilities, rated the way each Linux distribution rates them |
| Grype | Anchore | Finds known vulnerabilities, rated by CVSS |
| Syft | Anchore | Lists the OS and language packages in an image and writes its SBOM |

The two scanners often rate the same finding differently. Trivy uses each distribution's own severity, which is close to what the distribution will patch. Grype uses CVSS, so it rates more findings high. Neither is wrong, and I didn't want to make you pick one, so with both installed every scan runs both.

## Getting the tools

You don't have to install anything yourself. The Security page has a row for each tool, and when one is missing, **Get Trivy**, **Get Grype** or **Get Syft** downloads it after you confirm. Quayside fetches the official release from GitHub into its own folder and checks it against the checksum that release published. Nothing is installed system-wide, and the download shows its progress in the Activity panel.

If you'd rather manage the tools yourself, each row shows the `winget install` command, and Quayside uses a copy that's already installed on your PC. The row says which kind you have. A copy Quayside downloaded has a remove button; one you installed yourself doesn't, since it isn't Quayside's to delete.

The tools use the network twice: Quayside downloads them from GitHub, and Trivy and Grype download their vulnerability databases from their makers when they scan. The images themselves stay on your PC.

## Running a scan

**Scan All** scans every tagged image on the engine, and each row has its own **Scan** button. Quayside exports the image once, through the engine's own `save`, so scanning works the same on WSL Containers, Docker Engine and Podman. Trivy and Grype then read that export in turn. Each scan is a job in Activity that shows which step it's on and can be cancelled, and the notification when it finishes offers **View Report**.

Running both scanners takes about twice as long as running one. **Scan with** at the top of the page switches to Trivy or Grype on its own, and **All** goes back to both.

If one scanner fails, the scan keeps what the other found, and the report names the one that failed. A scan fails only when both do.

## Syft and the SBOM

**List Packages** on an image's Packages tab runs Syft over the same export. You get the OS release, the OS packages (apk, dpkg or rpm) and language packages such as npm, pip, NuGet, Go modules, Cargo and Maven, each with its version, licenses and the layer it came from. **Export SBOM** saves the list as CycloneDX JSON or SPDX JSON.

Quayside keeps that SBOM, and once it exists, scans read it instead of exporting the image again. Grype reads Syft's SBOM as it is. Trivy needed more work: it matches Debian and Alpine advisories by source package, and it reads source packages only from its own fields. So Trivy gets a copy of Syft's CycloneDX with each OS package's source package added. On `python:3.12-slim`, that copy finds the same 217 vulnerabilities as scanning the image, where Syft's unmodified SBOM found 45. Red Hat-based images are still exported for Trivy, because it needs data from the image that no SBOM records.

::diagram security-scan | Trivy, Grype and Syft, from one image to one report

## One report per image

When both scanners ran, a finding with the same ID in the same package version is one row in the report. It takes the higher of the two severities, and a **Found By** column names the scanners that found it. When they disagree, it shows both ratings.

Scanning `alpine:3.21` with Trivy 0.77.0 and Grype 0.124.0 shows both cases. CVE-2026-4738 in zlib is one row rated Critical, and **Found By** reads *Trivy Medium · Grype Critical*. CVE-2025-60876 in BusyBox's `wget` comes from Grype alone, with *No fix yet*. Trivy on its own would have rated the zlib finding Medium and missed the `wget` one.

The scanners also file some problems under different IDs. When Grype reports a GitHub advisory that has a CVE, Quayside shows the CVE, so the same problem lines up in both.

::shot image-security | The Security tab for shop-api:latest, with counts by severity, the fixable ones, and each vulnerability with the version that fixes it

The Security page ranks every image riskiest first, with how many findings have a fix and how many containers use the image. Sort by **In Use** and the images your containers run come to the top, which is usually the place to start.

## Asking about a finding

With [AI](/docs/ai) turned on, each vulnerability has an **Explain** button. The assistant starts from the scan, reads the image from its registry, inspects it, and tells you what the package does, whether anything running is exposed and what fixes it. With **Preview requests before sending** on, which is the default, you see exactly what goes to the model before it's sent.

::shot ai-answer | GitHub Copilot explaining CVE-2025-7783 in form-data, why shop-api carries it, and the npm command that fixes it

Agents can read scan reports and package lists through Quayside's [MCP server](/docs/mcp-server) with `list_scan_reports`, `get_scan_report` and `get_image_packages`. Starting a scan from an agent asks you first, like any other change.

## Try it

Open **Security** in the sidebar, or **Go to Security** in the command palette, and press **Scan All**. The [Security docs](/docs/security) cover every column and setting, and [Packages](/docs/image-details#packages) covers SBOMs. If a scanner reports something Quayside shows wrong, [open an issue](https://github.com/IEvangelist/quayside/issues/new).
