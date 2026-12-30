# A cluster Quayside can't reach says why, and gets back

Backlog id `kube-recovery`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | None |
| Touches | `src/pages/Kube.tsx`, `src/pages/KubeBrowser.tsx`, `src/components/KubeCluster.tsx`, `src-tauri/src/kube/cluster.rs` and `k3d.rs`, the cluster's CLI commands, demo fixtures for Kubernetes |

Why: Quayside's cluster in a WSL distro (`quayside-k3s`) stops whenever WSL stops idle distros, and at every `wsl --shutdown` or restart. The Kubernetes page then shows kubectl's own words, "Unable to connect to the server: dial tcp 127.0.0.1:6443: connectex: No connection could be made because the target machine actively refused it", with nothing to do about it. A cluster in containers (k3d on Docker Engine or Podman) can also lose its network or volumes to a clean-up, and then it can't start at all.

## Quayside's own cluster

- When the current context is Quayside's cluster and kubectl can't reach it, the page reads `kube_cluster_status` and says what's wrong in place of its content:
  - Stopped: "Quayside's cluster is stopped", with Start Cluster. The start's steps stream as setup's do, and the page loads when the API server answers. For a cluster in containers, the step that waits for the nodes also waits, for up to 30 seconds, until the API server answers `/version` four times in a row, a second apart, through the kubeconfig's address: right after a start, k3s lists the nodes it had before it stopped and then can drop a connection while it finishes starting. When the answers still aren't steady, the start goes on rather than failing. On Podman, each node is pinned to the address it was made with before it starts (`k3d::pin_steps`): Podman gave a container a new address every time it started, and k3s stops as it starts when its node's address in the cluster isn't on any of its interfaces, so Podman's restart policy started it again and again on new addresses, and the load balancer kept dialing one that was gone.
  - In containers, with its network gone: "Its network was removed, so it can't start", with Repair, which makes the network again as k3d made it (name and labels) and starts the cluster.
  - In containers, with a container or volume gone: Reset Cluster, which makes it again, empty, after a confirmation that names what's lost.
  - The WSL distro unregistered: Set Up Again.
- Under Start Cluster, a checkbox "Start it when I open Kubernetes", off by default, kept with the Kubernetes settings. A persisted field gets a fixture under `fixtures/v0.12.1/` and a test that loads the shapes before and after.
- The command palette gets Start Quayside's Cluster while it's stopped.
- `quayside cluster start` repairs a missing network the same way, and `quayside cluster` says when the cluster can't start and why. Every start goes through the same code (`start_any`), so Start in Settings and Start with Quayside repair it too.

## Other clusters

- For a context Quayside didn't make, kubectl's error becomes what it means, with an action:
  - connection refused: "Nothing answers at 127.0.0.1:6443. The cluster may be stopped, or this context points at an old address." with Try Again and Switch Context;
  - a timeout, a certificate Quayside can't verify, an expired or refused credential, and a name that doesn't resolve each get their own sentence and action.
- kubectl's own message stays under Details.

## Checks and docs

- Rust tests: the status of a cluster in containers with its network missing, and with a volume missing; Repair makes the network with k3d's labels; each kubectl error maps to its kind.
- Live tests on Docker Engine and Podman: stop the cluster, remove its network, Repair brings it back; then remove its server and that node's data, and Reset makes it again, empty. They're `kube::cluster::live::k3d_repair::{docker,podman}`, which `live.yml` runs with `cluster: none` (its k3d tests run there; the cluster input makes kind or minikube clusters for other tests). Podman refuses to remove a network a stopped container names, so the test deletes the file Podman keeps it in. Never stop, reset or remove the `quayside-k3s` distro on this PC: it's the maintainer's cluster. Its WSL path is covered by tests with a fake distro list.
- DOM tests for each state; a flow `e2e/flows/kube-recovery.mjs` over demo scenarios (a stopped WSL cluster, a cluster in containers without its network, another context refusing), in every audit mode.
- Performance: the page asks for the cluster's status only when kubectl fails, and polls nothing new while it waits.
- The Kubernetes docs page gets a section on a cluster that doesn't answer, with screenshots in light and dark.
- One CHANGELOG entry under `## [Unreleased]`.
