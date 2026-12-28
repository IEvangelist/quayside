# Compose samples

Apps written for Docker Compose, for trying Quayside's Apps page and its Preview for Kubernetes.

- `shop`: an nginx front end with its page and configuration mounted from this folder, an API and a worker built from source here, Postgres and Redis. It's the same app the demo shows. Run it from Quayside's Apps page (Open Compose File), or with `docker compose up --build`.
- `blog`: Ghost and MySQL, with a health check Ghost waits on and both databases' passwords in the environment. The demo shows it too.

`src-tauri/src/kube/convert/tests.rs` converts every app in `samples/` to Kubernetes manifests and compares them with the Kustomize folders in `src-tauri/tests/golden/compose-to-k8s/`, and its live test deploys `shop` to a throwaway k3d cluster. After changing the converter on purpose, write the golden folders again and review the diff:

```powershell
$env:QUAYSIDE_GOLDEN = "update"; cargo test --manifest-path src-tauri/Cargo.toml --lib kube::convert
```
