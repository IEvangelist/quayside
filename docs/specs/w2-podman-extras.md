# Pods, Kubernetes YAML, Quadlet and secrets for Podman

Backlog id `w2-podman-extras`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [w0-test-perf-infra](w0-test-perf-infra.md) |
| Touches | podman |

- Pods (`#/pods`, shown while Podman is active): a list with status, containers, infra and ports; create from containers; start, stop, restart and remove; a detail page with its containers and merged logs.
- Kube play: a YAML file or the editor, a dry-run summary of what it creates, then play (with replace). Generate Kubernetes YAML from a container or pod (view, copy, save).
- Quadlet, on Linux and on Podman machines with systemd: list units in `~/.config/containers/systemd`, generate a `.container` unit from a running container, enable and start it with `systemctl --user`, with status lamps.
- Secrets: list, create (the value is typed once and never logged or stored by Quayside) and remove; mount from the Run dialog.
- Checkpoint and restore with CRIU (rootful Podman on Linux; everywhere else, the reason).
- Tests: parsers, live on Podman in `live.yml`, flows, DOM. Docs: a new `podman` page. Shots `pods`, `podman-kube-play`, `podman-quadlet`. CHANGELOG.

## As built

- The backend is a module, `src-tauri/src/podman/`: `mod.rs` (capabilities `pods`, `kube.play`, `kube.generate`, `quadlet`, `secrets` and `containers.checkpoint`, with notes from `podman info` when Podman is rootless or CRIU is missing), `pods.rs`, `kube.rs`, `quadlet.rs`, `secrets.rs`, `checkpoint.rs`, `commands.rs`, `tests.rs` and `live.rs`. No flag: the Pods sidebar item shows while Podman is the active engine, and on other engines `#/pods` shows the reason with **Switch to Podman** when Podman is ready.
- Pods list from `pod ps --format json` beside the container list, and a pod's page from `pod inspect`. A pod with some containers running and some not is *Degraded*. Pod ports show once: Podman reports them on every member, so `endpoints::build` keeps one endpoint per address, port and protocol, on the infra container, and the Ports page shows it as the pod.
- Create Pod plans first (`podman_pod_plan`): the containers' ports, networks, host name, DNS and extra hosts move to the pod, and the plan refuses a name in use, a container already in a pod, one on the host's or another container's network, and two containers on the same port. The job then makes the pod and, for each container, stops it, renames it `<name>-before-pod` and recreates it with `--pod` from the same settings Duplicate reads (`ops::source`). A failed step removes what it made and puts the originals back.
- Kube play reads the YAML in Quayside (`kube::plan`) against the pods, volumes, secrets, containers and images the engine has, so the dialog's plan updates as you type without starting a process. Play writes the YAML to a file only this user can read in the data folder's `tmp`, runs `kube play` (with `--replace`, and `--start=false` when asked) as a cancellable job, and removes the file however it ends. Generate is `kube generate` with `--service` and `--type deployment`; Save generates again in the backend, so only YAML is written.
- Quadlet finds where units live (`Host::Local` or `Host::Machine`, system units for rootful Podman) and runs fixed POSIX scripts with their values as positional arguments, through `podman machine ssh` (with `sudo` for a rootful machine) off Linux. Values are checked against a safe character set, and a unit's text goes on stdin. The status is cached for a minute. Install reloads systemd, checks that Quadlet made the service (otherwise removes the file and returns the generator's `-dryrun` errors), then stops and renames the container `<name>-before-quadlet` and starts the service, undoing each step if the start fails and attaching the service's journal. Units Quayside wrote start with `# Written by Quayside`. Rootless units on GitHub's runner need `systemctl --user import-environment PATH`, which `live.yml` runs, or systemd finds Ubuntu's older `pasta`.
- Secrets are created with `secret create <name> -` and the value on stdin. `secrets::scrub` takes the value out of anything Podman prints back, and `podman_secret_create` records only the name. Listing uses `secret ls --format {{json .}}`, since Podman 6.2.1's `--format json` prints the word `json`. The Run dialog adds `--secret <name>,type=mount|env,target=…`, and Edit keeps the secrets a container gets as files (Podman's inspect doesn't list the ones given as variables).
- Checkpoint and restore are `container checkpoint` (with `--leave-running` and `--export`) and `container restore` (with `--import` and `--name`), as cancellable jobs. Detection refuses them on rootless Podman, without CRIU, and in a Podman machine, and the action returns the same reason.
- The Ports page asks `endpoints_inside` about containers whose port answered *TCP open* on Podman. It reads `/proc/net/tcp` and `tcp6` with `podman exec cat`, four containers at once, keeps each answer 55 s, and asks a running member for a pod's infra container, which has no `cat`. A port with nothing listening inside reads *No reply*, *Nothing listens inside the container*.
- The change timeline credits pod creation and actions, kube play and unit installs and actions to whoever asked, through `timeline::acting`.
- MCP toolset `podman`: `list_pods`, `pod_action` (asks first), `generate_kube`, `play_kube` (shows the plan and asks first; refuses YAML with a Secret) and `list_secrets`. No tool takes a secret's value. With it the catalog is 47,294 of 60,000 bytes, and core 11,879 of 13,000.
- CLI `quayside pods [<pod>]` (`src-tauri/src/cli/commands/pods.rs`).
- Polling with Podman: 6 engine calls a minute on Pods, a pod and the units tab, 4 on secrets, 5 on Ports, none while hidden (`src/test/perf/podmanPolling.dom.test.tsx`). The Pods page and its dialogs load on first use, so startup JavaScript stays under the 900 KB budget.
- Live tests in `podman/live.rs` run on every engine: Podman does the work and the others must refuse with a reason. On rootless Podman 6.2.1 in `live.yml` all six pass, Quadlet included (`QUAYSIDE_LIVE_QUADLET=1`); checkpoint there checks the rootless refusal.
- Docs: `podman.md`, with `ports.md`, `troubleshooting.md`, `privacy.md`, `command-line.md`, `mcp-server.md` and compatibility rows. Shots `pods`, `podman-pod`, `podman-kube-play`, `podman-quadlet` (and `podman-quadlet-linux`), `podman-units` and `podman-secret`.
