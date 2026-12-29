# Alert rules on every log

Backlog id `log-alerts-everywhere`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | `log-alerts` (shipped) |
| Depends on | [Log queries and alert rules](w2-log-queries.md), [Pods, Kubernetes YAML, Quadlet and secrets for Podman](w2-podman-extras.md), [Dev Containers as apps](w2-devcontainers.md), [Kubernetes on every OS](w2-kube-everywhere.md) |
| Touches | `logalerts/` (runner, scopes), `src/components/logs/AlertRules.tsx`, `src/lib/logalerts.ts`, the Logs tabs of Kubernetes apps, pods and dev containers |

Why: the Logs tab's query field, summary and saved queries work on every log Quayside shows, but alert rules cover only containers on the engine and Compose apps. A Kubernetes app's **Rules** dialog says "Kubernetes apps aren't covered yet" and the backend refuses the rule. A Podman pod's merged logs have saved queries and no rules. A dev container's rule names its container, and Rebuild makes a new container with a new name, so the rule stops following.

## Rules on a dev container

- A rule made from a dev container's Logs tab names the dev container (its folder and configuration, the `devcontainer.local_folder` and `devcontainer.config_file` labels the container already carries in `DevLabels`), not the container's name. The runner covers whichever running container has those labels, so a rule keeps following across Rebuild.
- A rule saved before this change on a dev container's name keeps working as a container rule. Nothing migrates it; the dialog shows it under the container's name.

## Rules on a Podman pod

- A rule made from a pod's merged logs covers every container in the pod, each read as its own source, so `service:` matches a container's name as it does in the pod's Logs tab.
- Containers that join or leave the pod (a restart, `podman pod create` from containers) are picked up from the engine's events, as Compose apps' are.
- The runner needs each container's pod. Read it where the container list already comes from (`podman ps` has `Pod` and `PodName`), not with an extra call per container.

## Rules on a Kubernetes app

- A rule on a Kubernetes app (`k8s/<namespace>/<name>`) covers the pods its selector picks, every container in each. Follow each with the follow the Logs tab uses (`kube::actions::kube_logs_follow`), from the time the rule started following, so lines from before aren't counted.
- Pods come and go with rollouts and restarts. Watch the app's pods with one watch (`kubectl get pods -l <selector> --watch -o json`, or the API's watch), not by polling. A pod that ends stops its follow; a new one starts one.
- A rule's firing names the pod and container that matched, and View Logs opens the app's Logs tab with the rule's query, as it does for a Compose app.
- When the cluster can't be reached, the rule's status says so ("Can't reach the cluster: ..."), and following starts again when it can. The rule doesn't fire a "no match" rule while the cluster is unreachable.
- Remove `KUBE_REASON` and its refusal. The editor, dry run and webhook test work as they do for an engine app.

## UX

- The **Rules** button appears on every Logs tab that has a query field: containers, Compose apps, dev containers, pods and Kubernetes apps. The dialog's heading names what the rule watches ("Alert rules for the shop app", "Alert rules for the api dev container", "Alert rules for pod web").
- **Settings** > **Alert rules** lists rules of every kind, each with its kind in words and an Open Logs link that goes to the right page.
- MCP: `get_log_alerts` reports the new kinds of rule and what each follows. No new tools.

## Tests

- Rust: `covers` and `plan` for dev containers (a Rebuild's new container is followed, the old one stopped), pods (a container joining the pod), Kubernetes (a pod list fixture from `kubectl get pods -o json`, a rollout replacing pods, an unreachable cluster). A firing from each kind, with the right source. A v0.12.0 `log-alerts.json` fixture, if one doesn't exist yet, loads unchanged.
- Vitest: `rulesFor` for each kind, and DOM tests for the dialog on a Kubernetes app, a pod and a dev container.
- Flows `e2e/flows/log-alerts-everywhere.mjs`: make a rule on a Kubernetes app and see it fire (demo scenario `log-alerts-everywhere-kube-fired`), the same for a pod and a dev container, a dev container rule surviving Rebuild, an unreachable cluster's status, and the flag off (no Rules button anywhere). a11y routes for each new dialog state.
- Live: a rule on a pod in a kind cluster (`gh workflow run live.yml -f engine=docker -f cluster=kind`, the cluster `kube::tests::live_logs_terminal_and_port_forward` uses) that fires on a line the pod writes; a rule on a Podman pod on CI's Podman; a dev container rule across Rebuild on this PC's WSL Containers.

## Performance

| Measure | Budget |
|---|---|
| With the flag off, or no rule on a kind | Nothing followed, no watch, no calls |
| A Kubernetes app with rules | One watch for its pods and one follow per container; no polling |
| Matching | As today's runner: the same compiled query, measured by the existing `logquery` benches |
| Startup JavaScript | Unchanged; the dialog loads with the Logs tab |

## Docs

- [container-details.md](../../website/content/docs/container-details.md#alert-rules): rules on pods, dev containers and Kubernetes apps, and how a dev container rule survives Rebuild. Remove the sentence that says Kubernetes apps aren't covered.
- [app-details.md](../../website/content/docs/app-details.md), the pods and Kubernetes pages, and [settings.md](../../website/content/docs/settings.md) where they mention rules.
- Shots: `logs-alert-rule-kube` (the Rules dialog on a Kubernetes app with a firing), light and dark.
- The As built sections of [w2-log-queries.md](w2-log-queries.md), [w2-podman-extras.md](w2-podman-extras.md) and [w2-devcontainers.md](w2-devcontainers.md), and `CHANGELOG.md` under Unreleased.
