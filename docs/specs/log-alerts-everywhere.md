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

## As built

- `Scope` (`logquery/saved.rs`) is a tagged enum of struct variants. An app or a container reads and writes as before, so `log-alerts.json` and `log-queries.json` from before load unchanged (fixture `v0.12.0/log-alerts.json`; the new kinds are in `v0.12.0/log-alerts-every-kind.json`). A dev container's scope keeps its folder, configuration file and key; the backend works its name and key out again from the folder and file when it checks a rule and when it loads the file, rather than trusting what the window sent.
- The runner (`logalerts/runner.rs`) plans one follow per running container with the rules that cover it, each with its own source: the Compose service or the container's name for apps and containers, and the container's name for pods and dev containers, so `service:` matches a pod's container as the pod's Logs tab shows it. A container's pod comes from the container list's own `podman ps`, which passes `--pod` because Podman leaves `PodName` empty without it (the Podman live test found this on Podman 6.2.1); with `IsInfra`, through `engine::listed_containers`. Infra containers aren't followed. A dev container's containers are the ones whose labels give its key, every container of the project for a Compose dev container, so Rebuild's new container is followed and the old one's follow stops.
- Kubernetes apps run in `logalerts/kube.rs`, one task per app with enabled rules, in the context `kube.json` names; with no such rule nothing reads the cluster or `kube.json`. The task lists the namespace's workloads and pods once, works out the app's pods as `kube::map` groups them (a ReplicaSet's pods go to its Deployment by `pod-template-hash`), and watches pods with `kubectl get pods --watch --output-watch-events -o json`, narrowed with `-l` when every workload's pod template carries the label the app is grouped by. A pod of a workload it hasn't seen takes one more listing, 2 seconds after the first such pod. Each running container is followed with `kubectl logs -f --timestamps --since-time` from when the rule started following, or from just after the last line read, so a line read twice counts once; a container that restarts is read again as its new instance, the way kubelet names log instances. A follow that fails while its container runs is tried again after 5 seconds, doubling to a minute.
- A cluster that can't be reached, or a watch the account may not make, puts the reason in the rule's status as `problem` ("Can't reach the cluster: ...", "This account can't watch the app's pods: ..."). Nothing of the app's is followed meanwhile, so its quiet rules can't fire, and the task tries again after 5 seconds, doubling to a minute. A watch that ends after 30 seconds is the API server closing it, and starts again without a pause. `kube_select` moves every watch to the new context.
- A firing on a Kubernetes app carries `context` and `pod` and no engine; `recent` hands it to insights whatever the engine. Insights name the pod and container, a Podman pod's subject is `SubjectKind::Pod`, and View Logs opens the Logs tab the rule was made on. Webhooks send `namespace`, `context` and `pod` for a Kubernetes app, `pod` for a Podman pod, and `devContainer` and `folder` for a dev container; an engine's rules send what they sent before.
- `get_log_alerts` reports each rule's kind (`watches`), what it follows, its context and its problem. No new tools.
- Performance: with no rule of a kind, nothing of that kind is listed, watched or followed, and with the flag off nothing runs (`docs/performance.md`, Log queries and alert rules). Matching is the same compiled query as before, so the `logquery` benches cover it. Startup JavaScript grew 10 bytes (889,919 to 889,929 in `index.js`); the dialog still loads the first time it opens.
- UI: `AlertTarget` in `src/lib/logalerts.ts` says what a Logs tab's rules are about, and `rulesFor` picks them, with a dev container also listing rules saved earlier on its container's name. The dialog's heading, its lead sentence and the Can't follow lamp follow the kind; a Kubernetes app's rule says how many containers in how many pods it follows and in which context. Settings > Alert rules names each rule's kind and opens its Logs tab.
- Tests: Rust in `logalerts/tests.rs` (plans for every kind, Rebuild, a Compose dev container, the `podman/ps-5.json` listing, the `k8s/watch-rollout.txt` watch, a rollout, a crash loop, a failed follow, a relist, an unreachable cluster, one watch per app, firings and webhooks for every kind, and both fixtures); Vitest in `logalerts.test.ts` and `alertRules.dom.test.tsx`; 8 flows and 6 accessibility routes in `e2e/flows/log-alerts-everywhere.mjs`. Live: `logalerts::runner::live::a_pod_rule_follows_every_container_in_the_pod` (Podman 6.2.1 on CI), `a_dev_container_rule_follows_it_across_rebuild` (WSL Containers 3.1.0 on the test PC, Docker Engine 28.0.4 and Podman 6.2.1 on CI), and `logalerts::kube::tests::live_a_rule_follows_an_apps_pods_through_a_rollout`, which live.yml's `kube::tests::live` filter runs on kind 0.33.0 (Kubernetes 1.37.0).
