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

## Roles: main, init and sidecar

| Role | Compose today | Kubernetes |
|---|---|---|
| Main | a service other services may depend on | a container in `spec.containers` |
| Init | a service others depend on with `condition: service_completed_successfully`, which runs once and exits | `spec.initContainers` |
| Sidecar | a service with `network_mode: service:<main>` (shares the main's network namespace) | `initContainers` with `restartPolicy: Always`, or a second container in the pod |

The graph groups a sidecar under its main container and shows init containers as steps that run first, with their exit state (completed, failed, running). "Is my app up?" then means "every main container is running and healthy, and every init container completed", in both providers.

## Providers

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

1. Introduce the model types and convert Compose's summary and graph to them (no behavior change).
2. Add roles to Compose (init and sidecar detection), shown in the graph and lists.
3. Move preflight, mounts and watch onto the model as they're built.
4. Add the Kubernetes provider behind a capability check.
