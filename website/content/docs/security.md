---
title: Security
description: Scan your images with Trivy, Grype and Syft for known vulnerabilities and their packages and SBOMs, see which findings are fixable and which images are in use, and read each report.
share: See which of your images carry known vulnerabilities
---

The Security page scans the images on your engine for known vulnerabilities and ranks them riskiest first. Open it from **Security** in the sidebar, or with **Go to Security** in the command palette. Scans run on your PC with Trivy, Grype and Syft, all three free and open source: Trivy and Grype find vulnerabilities, and Syft lists each image's packages and writes its SBOM. Your images never leave your PC.

::shot security | The Security page with both scanners, totals by severity and scanned images

## Scanners

The Scanners panel at the top has a row for each scanner:

| Scanner | Maker | Severity ratings |
|---|---|---|
| Trivy | Aqua Security | Each Linux distribution's own, so they're close to what the distribution will patch |
| Grype | Anchore | CVSS, so it often rates more findings high |

When a scanner is missing, **Get Trivy** or **Get Grype** downloads it after you confirm. Quayside fetches the release it pins from GitHub into its own folder and checks it against the checksum it ships with, as it does for [offline bundles](/docs/offline). Nothing is installed system-wide. The download runs in [Activity](/docs/activity). The row also shows the `winget install` command if you'd rather install it yourself.

A scanner that's present shows its version and whether Quayside downloaded it or it was already installed on your PC. A copy Quayside downloaded has a remove button on its row; a scanner you installed yourself doesn't.

With both scanners present, every scan runs both and joins what they find, and both rows are tagged *Scans*. To scan with just one, which takes about half as long, pick it under **Scan with**; **All** goes back to both. If the one you picked goes away, Quayside scans with whichever is left.

## Packages and SBOMs

Below the scanners, **Packages and SBOMs** has a row for [Syft](https://github.com/anchore/syft), also from Anchore. Syft lists the packages installed in an image and writes its SBOM, on the Packages tab of the image's [details page](/docs/image-details#packages). **Get Syft** downloads a fixed Syft release and checks it against the checksum that release published; as with the scanners, the row shows the `winget install` command if you'd rather install it yourself, and a copy Quayside downloaded can be removed there.

When an image's packages are listed, a scan of it reads the saved SBOM instead of exporting the image again, and finds the same vulnerabilities. Trivy matches Debian and Alpine advisories by source package, which it only reads from its own fields, so it gets a copy of Syft's CycloneDX with them added: on `python:3.12-slim` that copy gives the same 217 findings as the image, where Syft's own gave 45. Red Hat-based images are still exported for Trivy, which needs data from the image that no SBOM records.

::diagram security-scan | Trivy, Grype and Syft, from one image to one report

## Scan images

**Scan All** in the header scans every tagged image on the engine. To scan one, use the button at the end of its row, which reads **Scan** or **Rescan**. Both stay disabled until a scanner is present. Quayside exports each image through the engine's own `save`, so scanning works the same on WSL Containers, Docker Engine and Podman. With both scanners, the image is exported once and each scanner reads it in turn; a scanner reads the image's saved SBOM instead when its packages are listed. Each scan is a job in Activity that streams its progress and can be cancelled. When it finishes, the notification offers **View Report**.

If one scanner fails, the scan still saves what the other found, and the report names the scanner that failed. The scan fails only when every scanner does.

## The image table

Above the table, the totals add up every scanned image's vulnerabilities by severity, with how many fixes are available. The header counts how many images have been scanned so far. Filter the table by image name.

| Column | Shows |
|---|---|
| Image | The name and tag, with the registry below (*Docker Hub* when there's no host) |
| Vulnerabilities | Critical, high, medium and low counts, *Not scanned*, or *Scanning…* |
| Fixable | Vulnerabilities with a fixed version available |
| In Use | How many containers use the image, or *Unused* |
| Scanned | How long ago the last scan ran |
| Scanner | The scanners that ran, with their versions |
| Size | The image's size on disk |

The list starts sorted by risk: critical counts first, then high, medium and low, with unscanned images last. Every column sorts, so sorting by **In Use** brings the images your containers run to the top. A clean image reads *No known vulnerabilities*.

## Reports

Open a row, or choose **View Report** from its menu, to go to the Security tab on the image's [details page](/docs/image-details). The report lists every vulnerability with its severity, package, installed version and the version that fixes it, and you can filter it or narrow it to one severity. If the image changed after the scan, a warning says the report is out of date, and **Scan Again** refreshes it.

Trivy and Grype sometimes file the same problem under different IDs. When Grype reports a GitHub advisory that has a CVE, Quayside shows the CVE, so reports from both scanners use the same ID.

When both scanners ran, a finding with the same ID in the same package version is one row. It takes the highest severity either scanner gave it, and a **Found By** column names the scanners that found it. When they rated it differently it shows each rating, such as *Trivy Medium · Grype High*.

> [!TIP]
> With [AI](/docs/ai) turned on, each vulnerability in a report has an **Explain** button that asks your model what it means for this image and how to fix it. With **Preview requests before sending** on (the default), you see the request before anything is sent.
