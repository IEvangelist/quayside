# Publish to the MCP Registry

Backlog id `w4-mcp-registry`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [w0-conflict-reducers](w0-conflict-reducers.md) |
| Touches | workflows |

- On release, run `mcp-publisher login github-oidc` and `mcp-publisher publish` with `server.json`. Check that `scripts/version.mjs` bumps its version, and make it do so if it doesn't. Validate `server.json` in CI.
- Docs: installing from the registry in `mcp-server.md`. CHANGELOG. Closes [#69](https://github.com/IEvangelist/quayside/issues/69).
