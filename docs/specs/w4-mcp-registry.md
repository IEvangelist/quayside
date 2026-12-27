# Publish to the MCP Registry

Backlog id `w4-mcp-registry`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [w0-conflict-reducers](w0-conflict-reducers.md) |
| Touches | `release.yml`, `mcp-registry.yml`, `server.json`, `scripts/version.mjs`, docs |

- On a Stable release, once it's published, `release.yml` calls `mcp-registry.yml`, whose publish job (the only one with `id-token: write`) runs `mcp-publisher` pinned by version and SHA-256: `validate`, `login github-oidc`, `publish --skip-existing` with the tag's `server.json`, then reads the version back. Previews aren't listed, since the registry would mark one as the newest version. The job is `continue-on-error`, so a failed publish never fails or undoes the release, and its summary gives the command that lists the release again (`gh workflow run mcp-registry.yml -f dry_run=false -f tag=<tag>`, from main only).
- A dry run (the release dry run, or the workflow by hand on any branch) checks `server.json` without signing in: its version, `mcp-publisher validate` against the registry, its links, and what the registry lists now.
- `scripts/version.mjs` edits `server.json` as JSON, setting its version and any package versions, and keeps its line endings. `scripts/server-json.test.mjs` (`pnpm test`) checks it against the registry's published schema, vendored by date in `scripts/mcp-registry/`, and against the rules the schema can't express: the app's version, the `io.github.<owner>/` namespace OIDC can publish to, and links to files the website serves.
- Docs: [releasing.md](../releasing.md#mcp-registry) and the release skill; `mcp-server.md` says the listing comes with the next release, and says how to find it there once a release has published; CHANGELOG. [#69](https://github.com/IEvangelist/quayside/issues/69) closes once the first release is listed.
