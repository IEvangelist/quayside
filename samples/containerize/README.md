# Containerize a Folder samples

Small projects, one per stack Containerize a Folder knows, that its tests run against. `src-tauri/src/craft/scaffold/tests.rs` drafts a Dockerfile, `.dockerignore` and `compose.yaml` for each one and compares them with the files in `src-tauri/tests/golden/containerize/`, then checks every Dockerfile with Quayside's own Dockerfile checks for each base the stack offers. The golden copies drop the leading dot, and each Dockerfile is stored as `Containerfile` so supply-chain scanners such as OpenSSF Scorecard don't read these expected drafts as Quayside's own build files.

The lockfiles here are only as complete as the tests need; nothing installs from them except the `node` sample's, which is real. That sample has no dependencies, so the live test (`containerize_builds_and_runs_the_node_sample`) builds and runs it without reaching a package registry.

After changing a generator on purpose, write the golden files again:

```powershell
$env:QUAYSIDE_GOLDEN = "update"; cargo test --manifest-path src-tauri/Cargo.toml --lib craft::scaffold
```
