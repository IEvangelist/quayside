# App model

How Quayside represents an app (a set of containers that belong together), so Compose and Kubernetes share one UI. Both providers are built: Compose (`appmodel.rs`, `apps.rs`) and Kubernetes (`kube/`, see [Kubernetes](#kubernetes)).

## Why a neutral model

Quayside runs Compose files itself: it parses them (`engine/compose.rs`), orders services by their dependencies and starts each one with the active engine (`apps.rs`). That works on engines with no Compose support of their own, such as WSL Containers. Kubernetes has the same ideas under other names (pods, init containers, sidecars, services, volumes), so the UI renders one model and leaves the translation to each provider.

## The model

```text
App
├── name, provider (compose | kubernetes), source (file, context/namespace)
├── workloads[]                 one per Compose service or Kubernetes workload
│   ├── name, replicas
│   └── containers[]            main, init or sidecar
│       ├── role                main | init | sidecar
│       ├── image, state, health, ports, mounts
│       └── engine id           the container (or pod container) this maps to
├── networks[]                  Compose networks; Kubernetes namespace + Services
├── volumes[]                   named volumes; PVCs
├── endpoints[]                 published ports; Services, port-forwards, Ingress
└── edges[]                     depends_on (with condition), network membership, mounts
```

Every view (app list, app graph, Network Map, logs, preflight, watch) reads this model.

### In code

The model lives in `src-tauri/src/appmodel.rs` and is what `apps_list` returns (`AppModel` in `src/lib/api.ts`):

- `AppModel`: name, provider, file and folder, `workloads`, `networks`, `volumes`, `endpoints`, `edges`, `status`, `watch` (see [Watch](#watch)), plus the list's own facts (running count, when the file was opened, whether it's missing).
- `Workload` → `AppContainer`: role, `sidecarOf`, the engine container (`containerId`, `containerName`), image and whether it's built, state, health, `exitCode` for stopped containers, ports (live once created, as declared before), network keys and mounts.
- `Edge`: `dependsOn` (with its condition), `sharesNetwork` (main → sidecar), `network` (service → network key) and `volume` (service → volume key).
- `AppStatus`: a phase (`notStarted`, `starting`, `up`, `partial`, `stopped`, `unhealthy`, `failed`, `missing`) with counts of long-running containers up and init steps done, and one sentence when something's wrong.
- Kubernetes adds optional fields that Compose leaves out of its JSON: a workload's `kind`, `ready` replicas and `pods`; a container's `reason` (`CrashLoopBackOff`, `ImagePullBackOff`, `OOMKilled`…) and `restarts`; and the app's `kube` (its id `k8s/<namespace>/<name>`, context, namespace, what grouped it, Services, claims, Warning events and port-forwards).

`src/lib/apps.ts` reads it for the UI: containers in list order (each sidecar after its main), role-aware lamps, and the graph layout.

## Roles: main, init and sidecar

| Role | Compose today | Kubernetes |
|---|---|---|
| Main | a service other services may depend on | the container in `spec.containers` that `kubectl.kubernetes.io/default-container` names, else the first |
| Init | a service others depend on with `condition: service_completed_successfully`; or one with an explicit `restart: "no"` that others depend on and that has no health check or published ports | `spec.initContainers` (each waits on the one before, the last on the main), and every container of a Job |
| Sidecar | a service with `network_mode: service:<main>`, or `container:<name>` naming another service's container (a sidecar of a sidecar belongs to the main at the top) | `initContainers` with `restartPolicy: Always` (native sidecars), and the pod's other `containers` |

The graph groups a sidecar under its main container and shows init containers as steps that run first, with their exit state (completed, failed, running). "Is my app up?" then means "every main container is running and healthy, and every init container completed", in both providers. Compose sidecars count as long-running, like mains.

Quayside's Compose runner honors `network_mode`: a sidecar is created with `--network container:<main's container>`, starts after its main, joins no network of its own (no aliases, host name or ports, which the engines refuse there), and is recreated whenever its main is. `host`, `none` and `bridge` pass through to the engine. Init containers rerun on each Start, as `docker compose up` does, and what waits on them starts only after they exit with 0.

## Preflight

`src-tauri/src/preflight.rs` checks an app before it starts, from the compose file and the engine. The file is read leniently (`compose::load_lenient`): what a normal load refuses comes back as issues instead of an error, so each one can be explained. Facts about this PC and the engine (bind sources, ports in use and who holds them, local images' architecture and health checks, existing networks and volumes) are gathered once; every check is a pure function over the parsed project and those facts. Findings share network diagnostics' shape: severity (problem, warning, note), what it means, a fix, and a snippet to copy.

Start and Apply Changes run it first. Problems ask before going ahead (Start Anyway or Cancel); warnings and notes don't. The app's Checks tab shows the latest run.

## Mounts

`src-tauri/src/mounts.rs` groups every mount of a container or an app by source (a folder on this PC, a named or anonymous volume, or tmpfs), from one inspect of every container, and adds services that aren't created yet from the compose file. Each source lists the paths it's mounted at in scope, who else mounts it, and for folders on this PC whether they exist and are empty. Volume sizes are counted on request with `du` in a read-only helper, since that reads every file.

## Watch

`develop.watch` (Compose's own rules for a development loop) is read by `compose.rs` with the rest of the file, interpolated like everything else, and checked: each rule needs a path and a known action (`sync`, `rebuild`, `restart`, `sync+restart`, `sync+exec`); sync actions need an absolute `target`; `rebuild` needs a `build:` section; `sync+exec` needs `exec.command`; a folder already bind-mounted where it would sync is skipped, as Compose does. Rules that don't pass are left out with a sentence each, shown on the app and in its Watch tab. Watch rules never join a service's config hash, so adding them doesn't recreate anything.

The model carries them as `WatchSpec` (workloads, each with its build context and rules, plus the issues), which `AppProvider::watch_spec` reads fresh from the app's source. `src-tauri/src/watch/` runs them:

- **Watching** (`mod.rs`): one session per app, with one native watcher (`notify`: ReadDirectoryChangesW on Windows) on each distinct rule path, recursive for folders. Paths inside an already-watched folder share its watch. Nothing polls: an idle session sleeps on its channels, and no engine command runs until a file changes. A watched folder that disappears, or a watcher error, pauses that path (Waiting) and looks again after 1, 2, 4… up to 30 seconds; when it's back, everything under it counts as changed. An overflowed event buffer (Windows drops events when a burst, like a large `git checkout`, outruns it) counts as a change to every path.
- **What's gone after lost events** (`sync.rs`, `Synced`): a full re-sync copies everything, but a deleted file sends no event to replay. So each syncing rule remembers what it has put in the container (container paths of files and of the empty folders it created): what its folder held when the session started (walked in the background; rules with `initial_sync` learn it from that sync), plus every sync that landed, minus what those deleted. When a rule's whole folder is re-synced (after an overflow, or when a missing folder is back), what it remembers and the walk no longer finds is deleted with the same batched `rm`; a remembered empty folder that has files now isn't. Only paths Quayside knows came from this PC are ever deleted.
- **Which files count** (`ignore.rs`, `sync.rs`): a rule's `ignore` (relative to its path), the build context's `.dockerignore` (relative to the context, for every rule of a built service) and `include` when set. Patterns follow `.dockerignore`, not `.gitignore`: anchored at their root, `*` within a folder, `**` across folders, `!` brings files back even inside an excluded folder, and the last match wins. `.git`, `.idea` and `.vs` folders and editor and OS scratch files (Vim swap files and `4913`, `~` backups, Emacs locks, JetBrains safe-write copies, Office locks, `.DS_Store`, `Thumbs.db`) never count. Every rule a file matches acts on it, as in Docker Compose.
- **Only real changes** (`fingerprint.rs`): each rule remembers the size, modification time and xxh3 hash of every file it took, and an event whose file still matches does nothing, since Windows, antivirus and indexers often report one save twice. Size and time decide when they can; the hash decides when the time changed (a touch) or is too close to when it was read to trust. Deletions and new folders always count, and when an action fails or you cancel it, what it took is forgotten so the next save counts.
- **When things run** (`plan.rs`, pure and clock-free): changes wait for 400 ms of quiet, or at most 2 seconds while they keep coming, and become one batch per service. A service runs one batch at a time; changes during it become exactly one follow-up. A rebuild change while a rebuild is still building cancels it, and it starts over with everything both asked for; once it's replacing containers it finishes, and the change follows.
- **Sync** (`sync.rs`): each changed path maps from the rule's path to its target (a watched file maps onto its target). What exists is copied as one tar through the engine's `cp - <container>:/`; what's gone is deleted with one `exec rm -rf --`; a folder that appeared is copied whole; a folder that only reports a change copies nothing. Folders already in the container aren't rewritten, so they keep their owners; empty new folders are created; files that start with `#!` stay runnable. `sync+restart` and `restart` restart the container afterward; `sync+exec` runs its command with `exec` (user, working folder and environment as written).
- **Rebuild**: runs through `builds::run`, the Build dialog's path, so it shows on the Builds page with its log and in Activity, where Cancel stops it; then `apps::recreate` replaces the service's container (and sidecars sharing its network) the way Apply Changes does, without waiting on dependencies. An image that didn't change keeps its container. A rebuild skips the batch's syncs: the new container starts from the new image.

Watching stops when the app is stopped or removed from Quayside, when its containers all stop (checked once, 1.5 s after a container stops, and never while Watch itself is restarting or rebuilding), when the engine changes, and when Quayside quits. Turning Watch on is remembered per app (`watch.json` beside the app list); starting the app from Quayside again (Start, Restart or Apply Changes) resumes it, and Apply Changes restarts a running session so it follows the file's latest rules. Turning Watch off forgets it. Nothing resumes on its own at launch. The app's Watch switch and **Start Watching** / **Stop Watching** in the command palette (on the app's page) do the same thing.

Sessions reach the engine through the `Engine` trait (`run`, `copy_archive`, `containers`, `container_action`, implemented by `Backend`) and the app through `Host` (notices, the engine, the session list, rebuilds; implemented by `AppHandle`). Tests (`runner_tests.rs`, and `sync.rs` for the archive and batched `rm`) run sessions against the fakes in `fake.rs`, so routing, waiting for folders, re-syncing after lost events, superseded and committed rebuilds, and how a session stops are covered without an engine.

**Add Watch Rules** (`propose.rs`) suggests rules for each service built from source that has none, from its build context and its Dockerfile's last stage: dependency manifests (package.json and lock files, requirements.txt, pyproject.toml, Gemfile, composer.json) and the Dockerfile rebuild; what the Dockerfile copies (resolved against `WORKDIR`) syncs to the same place, restarting for code an interpreter loads at startup and not for static folders (`public`, `static`, `templates`…); a whole-context `COPY . <dir>` becomes one rule that ignores the manifests; compiled code (Go, Rust, .NET, Java), or a Dockerfile Quayside can't read, gets one rebuild rule for the context. Rules never overlap, so they behave the same in Docker Compose. The suggestion can always be copied; Quayside adds it to the file only when it can do so as text, keeping comments, quoting and line endings: each service's `develop:` block goes after its last line, indented like its keys, and only when the file reads back as the same app plus the new rules, and hasn't changed since the suggestion was made. A service written on one line (`web: { … }`), a file indented with tabs, or one that already has `develop:` is copy only.

## Providers

```rust
trait AppProvider {
    fn kind(&self) -> ProviderKind;
    fn discover(&self, containers: &[Container]) -> Vec<AppModel>;   // what's known and running
    fn watch_spec(&self, source: &Path) -> EngineResult<WatchSpec>;  // develop.watch, read fresh
}
```

That's the trait as built, and Compose (`ComposeProvider`) implements it, with its actions in `apps.rs`. Kubernetes (`KubernetesProvider` in `kube/`) meets Compose at the model instead: its discovery asks a cluster, asynchronously and with no engine involved, rather than reading an engine's containers, so it has `discover` and `act` of its own and the UI, the MCP tools and the AI assists read the `AppModel` both return. The fuller shared shape, once a third provider needs it:

```rust
trait AppProvider {
    fn kind(&self) -> ProviderKind;
    async fn discover(&self) -> EngineResult<Vec<AppSummary>>;           // what's known and running
    async fn load(&self, source: &AppSource) -> EngineResult<AppModel>;  // the full model
    async fn act(&self, app: &AppSource, action: AppAction, token: &CancellationToken, log: Log<'_>) -> EngineResult<()>;
    fn logs(&self, app: &AppSource) -> LogSources;                       // which containers to merge
    fn watch_spec(&self, app: &AppModel) -> Option<WatchSpec>;           // develop.watch and the like
}
```

- **Compose** wraps `compose.rs` and `apps.rs`. Its actions are up, down, start, stop, restart, pull, build and apply.
- **Kubernetes** drives `kubectl` against a context the user picks. See below.
- **Dev containers** (`devcontainers/`) are the third provider. They meet the others at the model too: `devcontainers_list` returns each one as an `AppModel` with `provider: "devcontainer"` plus what makes it a dev container, so the Apps page lists all three while `apps_list`, insights and the AI keep seeing Compose apps only. See below.

## Dev containers

`src-tauri/src/devcontainers/` finds dev containers the way VS Code's Dev Containers extension and the Dev Container CLI make them, and acts on them.

- **Discovery** (`mod.rs`): the CLI labels each container with `devcontainer.local_folder` and `devcontainer.config_file` (Windows paths with a lower-case drive letter). Containers group by the pair, compared the way the CLI compares paths (`paths.rs`), so one key (`key()`, 12 hex digits of a SHA-256) covers every container one dev container ever had. A Compose dev container's labeled service claims its whole Compose project, and the Apps page hides that project's Compose entry. Folders opened with **Open Dev Container…** are remembered in `devcontainers.json` (newest first, 30 at most; a fixture of the first shape is in `tests/fixtures/v0.12.0`), so they list before they're built. Rebuild remembers its folder too, since the CLI removes the old container before it makes the new one.
- **Reading devcontainer.json** (`jsonc.rs`, `config.rs`): comments and trailing commas become spaces byte for byte, so serde_json's line and column still point into the original. A mistake becomes a `Problem` (a sentence, the line and column in characters, the lines around it), and a missing comma at the end of a line points at that line rather than at the next value. `config.rs` keeps what the page shows: the image, Dockerfile or Compose files, features and options, forwarded ports with their labels, lifecycle commands in run order, users, the workspace folder (the CLI's rule: `/workspaces/<git root's name>/<path below it>`), and the names, never the values, of the environment variables it sets. Files over 1 MB, or on network shares, aren't read.
- **Model**: one container (or a placeholder from the image before it's built) per workload; Compose dev containers are every service of the project. `provider` is `devcontainer`, `file` is empty (so Compose's preflight and actions don't apply) and `dir` is the folder. The change timeline keeps a non-Compose dev container under `dev-container-<key>` (`timeline_app`), so its history continues across the new containers rebuilds make.
- **Actions** (`actions.rs`), each an Activity job credited on the change timeline: Start, Stop and Remove act on its containers, or through the Compose runner on its project; Rebuild runs `devcontainer up --remove-existing-container --log-format json` (`tool.rs`) and reads the CLI's JSON log into steps (remove, initialize, image, create, then each lifecycle command), batched every 100 ms. Cancel ends the CLI's whole process tree. The CLI drives the engine's own CLI with Quayside's context or host, or, for WSL Containers and Docker Engine in a WSL distro, the docker CLI through Quayside's Docker API.
- **VS Code** (`vscode.rs`): **Open in VS Code** runs `code --folder-uri vscode-remote://dev-container+<hex>/<workspace>`, the hex being the folder for the default configuration, or a JSON object naming the folder and the devcontainer.json for another.
- **Per container**: logs merge as an app's do; the terminal runs `exec -it --user <remoteUser>` with the last user the CLI's `devcontainer.metadata` label sets, in the workspace folder.
- **Agents**: the `devcontainers` MCP toolset has `list_dev_containers` and `rebuild_dev_container`, which always asks.

The live test `devcontainers::live::dev_container_lifecycle` builds `samples/devcontainers/hello` with the pinned CLI through `npx`, finds it by its labels, rebuilds, stops, starts and removes it, and cleans up after itself on every engine.

## Kubernetes

`src-tauri/src/kube/` drives the `kubectl` on PATH (never bundled) with `--context` set to the one picked on the Apps page, saved with the namespace in `kube.json` (none means every namespace but the cluster's own: `kube-system`, `kube-public`, `kube-node-lease`, `local-path-storage`). It never writes the kubeconfig.

- **Contexts** (`mod.rs`): `kubectl config view -o json` gives the contexts, their servers and default namespaces, and kubectl's current one; credentials aren't read. No kubectl or no context reads as a problem sentence, and the UI turns it into a set-up checklist (`KubeSetup` in `src/components/KubeCluster.tsx`).
- **Discovery** (`mod.rs`, `objects.rs`): one `kubectl get deployments.apps,statefulsets.apps,daemonsets.apps,replicasets.apps,jobs.batch,pods,services,persistentvolumeclaims -o json` and one `kubectl get events --field-selector type=Warning -o json`, in parallel. A partly denied `get` still prints what it could list, so the denials (`Error from server (Forbidden): …`) are kept as warnings, word for word, and the rest maps as usual.
- **Mapping** (`map.rs`, pure, tested with real `kubectl` output in `tests/fixtures/k8s`):
  - Apps: workloads group by `app.kubernetes.io/part-of`, then `app.kubernetes.io/instance`, then Helm's `meta.helm.sh/release-name` annotation, on the workload or its pod template; what's left in a namespace is one app named after it. Pods find their workload through owner references (a ReplicaSet's pods belong to its Deployment); a pod with no controller is a workload of its own. Jobs a CronJob made are left out. Services join the app whose workloads they select, claims the app whose pods mount them (a StatefulSet's `<template>-<name>-<ordinal>` included); neither makes an app.
  - Containers: names are the workload's for the main container and `<workload>/<container>` for the rest, so they're unique in the app. Each takes the worst state across the workload's pods (stuck waiting reasons, then crashes, unschedulable, not ready, starting, running), and that pod is its `containerId`; a finished Job or a workload scaled to 0 stands in for its pods (`job/seed`). Running and not ready is health `starting`, or `unhealthy` once a probe's `Unhealthy` event names the pod.
  - Edges: init containers wait on each other in order and the main on the last (`dependsOn`, completed); sidecars share the main's network; the main mounts the workload's claims.
  - Endpoints: load balancer addresses, and Quayside's port-forwards, which also show as published ports on the container they reach. ClusterIP and NodePort Services aren't reachable from this PC as they are, so they're listed on the app (`kube.services`) without an endpoint.
  - Status: the model's rule (`appmodel::status`), then why: a stuck reason (`ImagePullBackOff` with the registry's answer from the `Failed` event, `CrashLoopBackOff` with the exit code and restarts, `OOMKilled`, `CreateContainerConfigError` with its message) makes the app unhealthy, or failed for an init step; a pod the scheduler can't place makes it partial with the `FailedScheduling` message; a failing probe gives its message; pods still being created read as starting; all workloads at 0 replicas read as stopped.
- **Actions** (`actions.rs`), each an Activity job with kubectl's output: `kubectl apply -f` (a folder with `--recursive`), `rollout restart` (Deployments, StatefulSets, DaemonSets), `scale` (Deployments, StatefulSets), `delete`. Kinds come from a fixed list and names can't become flags.
- **Per container**: logs through the structured log viewer (`kubectl logs -f --timestamps --tail N -c`, read by the same `LogStream` as engine logs), a shell in the terminal's pseudo-console (`kubectl exec -it … -- sh -c 'bash or sh'`), and port-forwards (`kubectl port-forward --address 127.0.0.1 service/<name> :<port>`) that Quayside keeps running until they're stopped or it quits.
- **Gating**: when an app opens, the UI asks `kubectl auth can-i` once for each action it offers (patch for restart and `…/scale`, delete, `pods/log`, `pods/exec`, `pods/portforward`) and disables what isn't allowed with the cluster's reason.
- **Agents and AI**: the MCP app tools take Kubernetes apps by id (`k8s/<namespace>/<name>`): `list_apps` lists both providers, and `get_app`, `get_logs`, `restart_app`, `restart_service` (a workload) and `remove_app` work on them. **Diagnose** on a Kubernetes app sends its workloads, pods, Warning events, Services and the last lines of the containers in trouble.

The live test `kube::tests::live::live_sample_app_end_to_end` applies `samples/k8s/shop` to a throwaway cluster and checks discovery, roles, a bound claim, restart, scale, a scheduler event, RBAC denials and delete.
## Order of work

1. Introduce the model types and convert Compose's summary and graph to them (no behavior change). Done.
2. Add roles to Compose (init and sidecar detection), shown in the graph and lists. Done.
3. Move preflight, mounts and watch onto the model as they're built. Done.
4. Add the Kubernetes provider behind a capability check. Done.
