---
section: Dockerfile editor
---

- **+** on the Builds page, **New Dockerfile…** in its Dockerfiles section and **New Dockerfile…** in the command palette create a Dockerfile in a folder you choose. When Quayside finds a project it knows in the folder, the first starter is the Dockerfile Containerize a Folder drafts for it; there's also one for each language, a static site served by nginx, a multi-stage skeleton and an empty file. Each starter shows its preview and what Quayside's checks find in it, and none has problems or warnings. Create adds the starter's `.dockerignore` when the folder has none, never replaces a file, and opens the new Dockerfile in the editor.
- Containerize a Folder drafts Go and Rust images on Debian 13, and builds Go with the newest release, since `go.mod`'s `go` line is the oldest Go that builds the module.
