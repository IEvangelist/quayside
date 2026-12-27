# Local domains with HTTPS

Backlog id `w3-local-domains`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | `local-domains` |
| Depends on | [w1-endpoints](w1-endpoints.md), [w0-flags-policy](w0-flags-policy.md) |
| Touches | ports, certificates |

Why: [docker/for-mac#155](https://github.com/docker/for-mac/issues/155) (191 reactions) and [#2721](https://github.com/docker/for-mac/issues/2721). Only OrbStack has this, and only on macOS.
- A reverse proxy in Rust (hyper and rustls) on 127.0.0.1 ports 80 and 443 (8080 and 8443 when those are taken; on Linux, high ports unless a capability is granted, which the UI explains). It routes `<service>.<project>.localhost`, `<container>.localhost` and names from a `dev.quayside.domain` label to the published port, so it works on every engine. HTTP redirects to HTTPS, and WebSockets and HTTP/2 pass through.
- A local certificate authority made with `rcgen` and name-constrained to `.localhost`, so it can't issue certificates for real domains. Its key lives in the keyring; certificates per name are issued on demand and cached. Trusting it is explicit: the CurrentUser Root store on Windows (Windows asks), the login keychain on macOS, and the system store and browsers' NSS databases on Linux (with the command shown). Remove CA undoes it.
- Browsers and curl resolve `*.localhost` to loopback. Other tools get optional hosts-file entries (administrator rights) or a note in the docs.
- Names show on the Ports page and on app graph nodes, and Open in Browser prefers them.
- Tests: routing, certificate issuance with name constraints, SNI, an HTTPS request through the proxy to a loopback upstream, flows, DOM. Performance: under 2 ms added per request at p50; certificates cached; no idle CPU.
- Docs: a new `local-domains` page; `privacy.md`. Shots `local-domains`, `local-domains-setup`. CHANGELOG.
