---
section: Dockerfile editor
---

- The Dockerfile editor's Optimize tab shows the last build of the file: its slowest steps, and each step's time or `cached` at the end of the line that ran it.
- The Security tab finds credentials written into a Dockerfile, keys and `.env` files copied into the image, downloads that skip their certificate check, and steps that run with the host's network or every privilege.
- A base image past its end of life gets a warning, from endoflife.date's dates for Node.js, Python, Go, .NET, Java, PHP, Ruby, Debian, Ubuntu and Alpine, and Fix moves it to the newest supported version of the same variant. A Debian release that only Debian LTS still fixes gets a note.
- The Security tab shows whether the base image is pinned, with Pin to Digest, and its last vulnerability scan, with a button that pulls and scans it.
- The Validate tab runs BuildKit's own checks on the text in the editor, as `docker build --check` does, and marks the warnings Quayside's checks find too. It needs Docker with Buildx 0.15 or later.
