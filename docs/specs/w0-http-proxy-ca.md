# One HTTP layer with proxy and certificate settings

Backlog id `w0-http-proxy-ca`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [w0-conflict-reducers](w0-conflict-reducers.md) |
| Touches | http, settings |

Why: corporate networks block adoption. reqwest 0.13 here already uses rustls with the platform verifier, so certificates in the OS store are trusted, and it reads static system proxies. Missing: PAC and auto-detect, explicit settings, added certificates, a way to test, and anything for the tools Quayside runs.

Backend:
- `src-tauri/src/http.rs` becomes the factory. `http::client(Purpose)` sets the timeout, user agent, redirect policy and body caps for each purpose, and every production construction site moves to it: `dashboard.rs:118` and `:210`, `hub.rs:659`, `otel.rs:1144`, `engine/registry.rs:84` and `:208`, `engine/versions.rs:225`, `telemetry.rs:887`, `updates.rs:87`, `layers/remote.rs:133`, `security.rs:437`, `ai/mod.rs:466`, `ai/runtime.rs:187`, `ai/voice/model.rs:248`. Loopback clients keep `no_proxy`.
- Modes in `network.json`: System (default), Manual (HTTP and HTTPS proxy URLs and a bypass list), PAC URL, and Off. Policy can set and lock each one: `http::settings::managed()` is the seam, returning what policy sets for `network.mode`, `network.httpProxy`, `network.httpsProxy`, `network.bypass` and `network.pacUrl` (empty until `policy.rs` reads them), and Settings shows locked values with "Set by your organization".
- System mode resolves per request through `reqwest::Proxy::custom`:
  - Windows: WinHTTP (`WinHttpGetIEProxyConfigForCurrentUser`, and `WinHttpGetProxyForUrl` with auto-detect and PAC).
  - macOS: CFNetwork (system settings and PAC).
  - Linux: environment variables and the desktop's settings. PAC on Linux is unsupported this round, and the UI says so.
  - Lookups run on a thread of their own with a 2 s timeout, are cached per scheme and host for 5 minutes, and fall back to direct with a Diagnostics note. (Not `spawn_blocking`: a runtime waits for its blocking tasks when it shuts down, so a lookup the system never answers would hold that up.)
- Proxy credentials (Basic) live in the keyring. Quayside's own client doesn't support NTLM or Kerberos proxies: a 407 offering them gets a clear message, and the troubleshooting docs point to a local relay such as Px.
- Added certificates: PEM files you add are stored in the data folder (they're public) and trusted alongside the OS store, through `rustls-platform-verifier`'s extra roots or a rustls config that combines both.
- Tools Quayside runs (`docker`, `kubectl`, `helm`, `trivy`, `grype`, `syft`, `cosign`) get `HTTP_PROXY`, `HTTPS_PROXY`, `NO_PROXY` and `SSL_CERT_FILE` from the same settings through `engine/cli.rs`.
- Diagnostics: the mode, and the proxy resolved for Docker Hub, GHCR and the update feed. Certificate interception detection: if the chain for `registry-1.docker.io` ends at a root that isn't public, it offers Add This Certificate.

Frontend: Settings > Network: the proxy mode with Test (a step timeline that resolves and fetches three endpoints), the certificates (subject, issuer, expiry lamp, fingerprint, Add, Remove) and the interception note.
Tests: unit (mode choice, bypass matching, the cache, PAC result parsing behind `cfg`); a loopback test proxy for Manual mode; certificates made with `rcgen` (a dev-dependency) proving an added root is trusted and an unknown one isn't; DOM; flows (the manual proxy test, an interception scenario).
Performance: cached lookups under 0.1 ms; the first lookup capped at 2 s; idle engine calls unchanged.
Docs: a new `network-settings` page; troubleshooting "Behind a corporate proxy"; `privacy.md` (no new endpoints). Shots `settings-network`, `settings-network-test`. CHANGELOG.
