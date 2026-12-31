---
section: Dockerfile editor
---

- The Dockerfile editor completes as you type: instructions and snippets, parser directives and BuildKit's check names, each instruction's flags and their values, `--mount` keys and values, the ARG and ENV a line can use, stages, files in the build folder for COPY and ADD, and base images, tags and digests. Images come from your engine, a built-in list of official images, Docker Hub, Quay, Microsoft Artifact Registry, GitHub and the registries you signed in to, each labeled with where it came from. Tags list newest first with when each was pushed and its size.
- Hovering an image on a FROM line shows when its tag was pushed, its size and platforms, whether your engine has it and its latest scan's counts; hovering a variable shows where it's declared and its default.
- **Settings** > **Builds** > **Suggest images from registries while you type** is on by default. Off, completion asks no registry anything. Organizations can lock it with the `imageSuggestions` key.
