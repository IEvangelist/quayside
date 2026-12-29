# Security review 5 fixes

Backlog id `sec-review-5`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None (the features keep their own flags) |
| Depends on | Everything that landed between 733bdeb5 and b8f0c6d5 |
| Touches | `podman/kube.rs`, `mcp/tools.rs` and `mcp/tools/` (podman, stacks, devcontainers, usb), `apps.rs`, `engine/windows/`, `dockerapi/upstream.rs`, `saver/engines.rs`, `org/bundle.rs`, `org/dockerapi.rs` |

Why: a security review of the code that landed between 733bdeb5 and b8f0c6d5 (Windows containers, USB devices, the flight recorder through the engine's API, Linux desktop integration, localization and the security review 3 fixes) found four high issues, one medium and two low. It found nothing to exploit in the flight recorder, the Linux desktop changes, the translations or the translate workflow.

## 1. play_kube's check reads YAML as Podman doesn't (high)

The security review 3 fix refuses agent YAML that reaches the host, but it parses with merge keys off and matches field names exactly, then hands Podman the original text. Podman applies `<<` merges and matches field names without regard to case (`sigs.k8s.io/yaml`), so `HostNetwork: true`, `Volumes: [{HostPath: {path: /}}]`, `SecurityContext: {Privileged: true}` or the same under `<<: *x` pass the check and run. Podman features the check doesn't model also reach the host: PersistentVolumeClaim annotations `volume.podman.io/type: none`, `device`, `mount-options: bind` and `import-source`; resource keys `podman.io/device=<path>`; `io.podman.annotations.volumes-from`; and seccomp or AppArmor `unconfined` annotations.

Fix:
- Check what runs, and run what was checked: parse with merge keys applied and field names matched as Podman matches them, then give Podman the YAML Quayside re-serialized from what it checked, never the original text.
- For agents, refuse every Podman feature above, each with a sentence naming the setting and the object, as the other refusals do. The window's Play Kube lists each in its confirmation.
- Tests: the review's YAML (capitalized fields, a merge key, a bind PVC, a device resource, each annotation) refused for an agent and listed for the window; a plain pod still plays; the YAML Podman receives is the checked one. Live on CI's Podman: the review's YAML refused, a plain pod plays.

## 2. Devices in run_container never ask (high)

`run_container` gained `devices`. Any path under `/dev/` passes (`/dev/sda`, `/dev/nvme0n1`, `/dev/mem`, `/dev/bus/usb`), and the call asks only as an ordinary change, so "Allow changes" or a session grant covers it. That gives an agent raw access to the host's disk on native Docker, or another distro's disk under Docker Desktop. `attach_usb_device` asks only as an ordinary change too.

Fix:
- Each device goes in the call's host list, so it always asks and no grant covers it.
- Agents may pass only the device nodes `list_usb_devices` reports for devices attached now (serial ttys and `/dev/bus/usb/BBB/DDD`); everything else, block devices included, is refused with the reason.
- `attach_usb_device` always asks.
- Tests: `/dev/sda`, `/dev/mem` and `/dev/bus/usb` refused for an agent; an attached serial device asks every time, under Allow changes and after a session grant; attach asks every time.

## 3. The Windows engine's data root can be claimed first (high)

The data root, `C:\ProgramData\Quayside Windows Engine`, is a folder any standard user can create first. The elevated setup reuses an existing root: `icacls /grant:r` replaces only SYSTEM's and Administrators' entries, so other explicit entries survive `/inheritance:r`; `Get-Acl` and `icacls` follow a junction and change its target; an existing `config\daemon.json` is kept; and a new root inherits Users' create rights until `icacls` runs. dockerd doesn't fix an existing `--data-root`'s permissions. Another user can then plant `daemon.json`, change layers, or point a junction at an object-manager link while the service rests, turning dockerd's SYSTEM writes of `dockerd.pid` into an arbitrary file create or delete. Removing the engine with its data runs `Remove-Item -Recurse` elevated, which can follow junctions.

Fix:
- The elevated step creates the root with a protected DACL (SYSTEM and Administrators only) in one call, or under a parent only administrators can write, so there's no moment when Users can add to it.
- An existing root, or `config` inside it, that is a reparse point or has any entry other than SYSTEM and Administrators is moved aside (renamed with a timestamp, kept for the user to inspect) and a new one made; the result says so.
- `daemon.json` is always written by the setup.
- ACLs are set with `icacls` `/reset` or a full `Set-Acl` replacement, with `/L` so links aren't followed.
- Removal never follows links: it skips reparse points, or uses `rd /s /q`.
- Tests: the script's text for each case; live on `windows-latest` (`live.yml -f engine=windows`): a pre-created root with an extra entry for a throwaway SID, and a root that's a junction, are each moved aside and replaced, and removal of a root holding a junction leaves the junction's target untouched.

## 4. Compose and dev container checks read one file and run another (high)

`start_app` and the app actions check `host_access` on one read of `compose.yaml`, then `apps::run` reads the file again, with its env files, `extends` and `include`. `rebuild_dev_container` shows `initializeCommand` from an earlier read, and the Dev Container CLI reads `devcontainer.json` again when it runs. An agent that can write files can swap in `privileged: true` and `/:/host`, or a new `initializeCommand`, while the prompt is open or in a loop under Allow changes. Separately, Compose flags only `network_mode: host`, while `apps.rs` passes any other mode to `--network`: `ns:/proc/1/ns/net` (the host's on rootful Podman), `container:<a container on the host network>`, `slirp4netns:allow_host_loopback=true` and pasta options. `run_container` already refuses these.

Fix:
- Run exactly what was checked: hash every input (the compose file, env files, `extends` and `include` targets, `devcontainer.json` and the files it names) when the check runs, and refuse the run if any changed, saying which. Check `devcontainer.json` again immediately before calling the CLI.
- Any `network_mode` other than `bridge`, `none`, `default` or `service:<a service in the same file>` reaches the host: it always asks, and for agents it's refused as `run_container` refuses it.
- Tests: a file changed between the check and the run is refused, for Compose, an env file and `devcontainer.json`; each network mode above refused for an agent; a `service:` mode within the file passes.

## 5. The Windows engine's pipe isn't checked (medium)

`engine::windows::pipe()` treats any openable `\\.\pipe\quayside_windows_engine` as the engine, and the Docker API endpoint and the resource saver route to it without checking who serves it. Pipe names are shared by every session on the computer, the service is demand-start, and the resource saver stops it, so the name is often free. Another signed-in user can serve it and receive registry credentials, the environment of created containers, build contexts and copies, and can answer with made-up state.

Fix:
- Before trusting the pipe, and on every connection of its route, check that the server runs as SYSTEM or an administrator and that its process is the service's (`GetNamedPipeServerProcessId` against `QueryServiceStatusEx`), as `mcp/pipe.rs` and `dockerapi/holder.rs` already check their servers. Otherwise the engine is shown as not ready, with who holds the name, and nothing is sent.
- Tests: a stand-in pipe served by this process (not the service) is refused, through detection, the endpoint's route and the saver; the real service passes on `windows-latest`.

## 6 and 7. Two low ones

- `org/bundle.rs`: installing a bundle reopens it and unpacks the scanners' databases without hashing them again. Hash while unpacking and refuse a mismatch, as for tools, scanners and images.
- `org/dockerapi.rs`: `POST /plugins/pull`, `/plugins/{name}/upgrade` and Swarm's `services/create` and `update` pull from registries but are classed as other requests, so they skip `registries.allow`. Class them as pulls of the images they name, and refuse what the allowlist refuses. Tests for each.

## Docs

- [mcp-server.md](../../website/content/docs/mcp-server.md): what agents can't do with Kubernetes YAML, devices and network modes, and that devices always ask.
- [engines.md](../../website/content/docs/engines.md) (Windows containers): the data root's permissions, what setup does with an existing one, and the pipe check.
- [usb-devices.md](../../website/content/docs/usb-devices.md), [podman.md](../../website/content/docs/podman.md), [apps.md](../../website/content/docs/apps.md) and [dev-containers.md](../../website/content/docs/dev-containers.md) where they describe what asks.
- [managed-settings.md](../../website/content/docs/managed-settings.md): plugin pulls and Swarm services follow `registries.allow`.
- `CHANGELOG.md` under Unreleased.
