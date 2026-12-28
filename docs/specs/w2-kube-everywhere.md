# Kubernetes on every OS

Backlog id `w2-kube-everywhere`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [w0-http-proxy-ca](w0-http-proxy-ca.md), [w0-test-perf-infra](w0-test-perf-infra.md) |
| Touches | kube |

Why: Quayside's cluster is Windows only (`kube/cluster.rs:208-211`), pinned to one version (`:40-42`), with metrics-server off (`:297-300`). Docker, Rancher and OrbStack offer more.
- A cluster on macOS and Linux (and on Windows, for anyone who prefers it): k3s in containers on Docker or Podman through a pinned k3d (in the `dockertools.rs` table), managed by Quayside: create, start, stop, reset and delete; one server and up to two agents; local images copied into each node's containerd (the engine's `save` piped into `ctr images import`, since `k3d image import` fails on Docker Desktop's containerd image store). On Podman, Quayside starts a stopped cluster's containers itself: after a restart Podman's API doesn't always pass on the log lines `k3d cluster start` waits for. WSL Containers and Apple can't run privileged containers and say so; the WSL distro cluster stays on Windows.
- Versions: a bundled table of k3s releases with checksums or digests and upstream support status (supported, ends soon, end of life), picked at setup and changeable later by upgrading.
- Metrics: a switch for metrics-server on both kinds of cluster. The cluster browser's Nodes and Pods gain CPU and memory columns with sparklines from `metrics.k8s.io`, refreshed every 15 s and only while the browser is open; app workloads show their usage.
- Helm, with a pinned `helm`:
  - A Releases view with history (revision, status, chart, app version, date), values (yours and computed) and the manifest.
  - Upgrade…: a chart version from the repository or OCI registry, a values editor checked against `values.schema.json`, and a diff of rendered manifests from a server-side dry run.
  - Roll Back to revision N, with its diff; Uninstall, with a confirmation.
  - Install…, with Artifact Hub search and repository management.
- MCP toolset `kubernetes` with `helm_list`, `helm_history`, `get_metrics`, and `helm_upgrade` and `helm_rollback` (both ask first). CLI `quayside cluster ...`: `status`, `versions`, `setup`, `start`, `stop`, `upgrade`, `reset`, `remove` and `load`.
- Tests: unit (Helm output fixtures, the version table, k3d config); live (k3d on Docker Engine and rootless Podman in `live.yml`, and on Docker Desktop, with metrics and a Helm install, upgrade and rollback); flows; DOM; the command line against a stand-in app over a real pipe.
- Performance: metrics are polled only while visible; diffs are computed off the main thread.
- Docs: `kubernetes.md` (any OS, versions, metrics, Helm); compatibility rows. Shots `kube-cluster-setup`, `kube-metrics`, `helm-upgrade-diff`. CHANGELOG.
