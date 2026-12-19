# App model

How Quayside represents an app (a set of containers that belong together), so Compose today and Kubernetes later share one UI. This is the design; Compose is the only provider implemented so far.

## Why a neutral model

Quayside runs Compose files itself: it parses them (`engine/compose.rs`), orders services by their dependencies and starts each one with the active engine (`apps.rs`). That works on engines with no Compose support of their own, such as WSL Containers. The UI, though, talks about Compose concepts directly. Kubernetes has the same ideas under other names (pods, init containers, sidecars, services, volumes), so the UI should render one model and leave the translation to each provider.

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

- `AppModel`: name, provider, file and folder, `workloads`, `networks`, `volumes`, `endpoints`, `edges`, `status`, plus the list's own facts (running count, when the file was opened, whether it's missing).
- `Workload` → `AppContainer`: role, `sidecarOf`, the engine container (`containerId`, `containerName`), image and whether it's built, state, health, `exitCode` for stopped containers, ports (live once created, as declared before), network keys and mounts.
- `Edge`: `dependsOn` (with its condition), `sharesNetwork` (main → sidecar), `network` (service → network key) and `volume` (service → volume key).
- `AppStatus`: a phase (`notStarted`, `starting`, `up`, `partial`, `stopped`, `unhealthy`, `failed`, `missing`) with counts of long-running containers up and init steps done, and one sentence when something's wrong.

`src/lib/apps.ts` reads it for the UI: containers in list order (each sidecar after its main), role-aware lamps, and the graph layout.

## Roles: main, init and sidecar

| Role | Compose today | Kubernetes |
|---|---|---|
| Main | a service other services may depend on | a container in `spec.containers` |
| Init | a service others depend on with `condition: service_completed_successfully`; or one with an explicit `restart: "no"` that others depend on and that has no health check or published ports | `spec.initContainers` |
| Sidecar | a service with `network_mode: service:<main>`, or `container:<name>` naming another service's container (a sidecar of a sidecar belongs to the main at the top) | `initContainers` with `restartPolicy: Always`, or a second container in the pod |

The graph groups a sidecar under its main container and shows init containers as steps that run first, with their exit state (completed, failed, running). "Is my app up?" then means "every main container is running and healthy, and every init container completed", in both providers. Compose sidecars count as long-running, like mains.

Quayside's Compose runner honors `network_mode`: a sidecar is created with `--network container:<main's container>`, starts after its main, joins no network of its own (no aliases, host name or ports, which the engines refuse there), and is recreated whenever its main is. `host`, `none` and `bridge` pass through to the engine. Init containers rerun on each Start, as `docker compose up` does, and what waits on them starts only after they exit with 0.

## Preflight

`src-tauri/src/preflight.rs` checks an app before it starts, from the compose file and the engine. The file is read leniently (`compose::load_lenient`): what a normal load refuses comes back as issues instead of an error, so each one can be explained. Facts about this PC and the engine (bind sources, ports in use and who holds them, local images' architecture and health checks, existing networks and volumes) are gathered once; every check is a pure function over the parsed project and those facts. Findings share network diagnostics' shape: severity (problem, warning, note), what it means, a fix, and a snippet to copy.

Start and Apply Changes run it first. Problems ask before going ahead (Start Anyway or Cancel); warnings and notes don't. The app's Checks tab shows the latest run.

## Mounts

`src-tauri/src/mounts.rs` groups every mount of a container or an app by source (a folder on this PC, a named or anonymous volume, or tmpfs), from one inspect of every container, and adds services that aren't created yet from the compose file. Each source lists the paths it's mounted at in scope, who else mounts it, and for folders on this PC whether they exist and are empty. Volume sizes are counted on request with `du` in a read-only helper, since that reads every file.

## Providers

```rust
trait AppProvider {
    fn kind(&self) -> ProviderKind;
    fn discover(&self, containers: &[Container]) -> Vec<AppModel>;   // what's known and running
}
```

That's the trait as built: Compose (`ComposeProvider`) is its only implementation, and actions stay in `apps.rs` until a second provider needs them. The fuller shape it grows into:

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

- **Compose** wraps today's `compose.rs` and `apps.rs`. Its actions are up, down, start, stop, restart, pull, build and apply.
- **Kubernetes** drives `kubectl` against a context the user picks (kind, k3d, minikube or a remote cluster). It reads namespaces, Deployments, StatefulSets and Pods with their init and sidecar containers, Services and PVCs. Its actions are apply, delete, restart (rollout restart) and scale, with logs, exec and port-forward per container. Each capability is gated with a reason, as the engines are: no context means "Kubernetes isn't set up"; RBAC denials are reported as they are.

## Order of work

1. Introduce the model types and convert Compose's summary and graph to them (no behavior change). Done.
2. Add roles to Compose (init and sidecar detection), shown in the graph and lists. Done.
3. Move preflight, mounts and watch onto the model as they're built. Preflight and mounts are done; watch is next.
4. Add the Kubernetes provider behind a capability check.
