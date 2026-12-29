---
title: Podman
description: Pods, Kubernetes YAML, systemd units with Quadlet, secrets, and checkpoint and restore, when Podman is your engine.
share: Pods, Kubernetes YAML and systemd units for Podman
---

While Podman is the engine in use, the sidebar shows **Pods**, a page with tabs for pods, secrets and systemd units. **More** in a container's [details](/docs/container-details) header adds Podman's actions, and the Run dialog can give a container secrets. On another engine the sidebar has no **Pods**, and a link to the page says why.

::shot pods | Pods with what runs in each: metrics is degraded because Grafana exited

## Pods

A pod runs containers that share one network, so they reach each other on `localhost`, and Podman starts and stops them together. Each pod has an infra container that holds its network and published ports and runs nothing of yours.

| Column | Shows |
|---|---|
| Status | *Running*, *Degraded* when some of its containers run and some don't, *Paused*, *Stopped*, *Created* or *Failed*, and how many of its containers run |
| Containers | Each container with its state |
| Ports | What the pod publishes. Select a port of a running pod to open it in your browser |
| Infra | The infra container's ID |
| Created | When the pod was made |

A pod's **More actions** menu has **Start** or **Stop**, **Restart**, **Generate Kubernetes YAML…**, **Copy Pod ID** and **Remove…**. Remove stops a running pod first and takes its containers with it. Volumes and images are kept.

Select a pod to open its page: its endpoints, the namespaces its containers share, its infra container, networks and host name. **Containers** lists each container with its state and image, **Logs** follows the logs of all of them in one list, and **Details** has the command that made the pod, its DNS servers and extra hosts. On the [Ports](/docs/ports) page a pod's port goes to the pod. With [alert rules](/docs/container-details#alert-rules) on in Labs, **Rules** in the pod's Logs tab makes a rule that watches every container in the pod, including one that joins it later.

::shot podman-pod | A pod's page, with the containers it was made from kept until you remove them

::engines Pods: list, start, stop, restart and remove

### Make a pod from containers

**Create Pod…** asks for a name and the containers to put in it, then shows what changes before anything does. Podman can't move a container into a pod, so Quayside stops each one, renames it `<name>-before-pod`, and makes a copy in the pod under its own name. Their published ports move to the pod. If a step fails, Quayside puts the containers back as they were.

The originals stay, stopped, in case the pod needs a change. The pod's page offers **Remove the Originals** once it works.

Quayside won't make the pod when a pod by that name exists, a container is already in a pod or uses the computer's network or another container's, or two containers listen on the same port. The dialog says which.

## Kubernetes YAML

**Play Kubernetes YAML…** opens an editor. Paste YAML, **Open File…**, or **Use an Example**. As you type, Quayside reads the YAML and lists what Podman would make: each pod with its containers and images, the host ports it publishes, the volumes, Secrets and ConfigMaps, and the images Podman pulls. It also says what plays differently than the YAML asks, such as a Deployment's replicas, since Podman runs one of each, and what Podman leaves out, such as Services. **Play** stays off while something stands in the way: a pod or secret by the same name, which **Replace pods that already exist** removes first, or a host port another container publishes.

Settings that reach past the pod into this computer are each listed with a shield, naming the setting and the object: `hostPath` volumes, `privileged: true`, `allowPrivilegeEscalation: true`, `hostNetwork`, `hostPID` and `hostIPC`, added capabilities, an unconfined seccomp profile, and a host port published on every address, which `hostIP: 127.0.0.1` keeps to this computer. Podman's own ways past a container are listed too: a claim backed by a device or folder on the host (`volume.podman.io/device`), a device resource such as `podman.io/device=/dev/sda`, a seccomp or AppArmor profile from this computer, SELinux options, `procMount: Unmasked`, an image volume from Podman's storage, and annotations such as `io.podman.annotations.privileged` and `run.oci.*`. They don't turn **Play** off, since playing the YAML is your choice. When your organization [limits registries](/docs/managed-settings#allowed-registries), every image the YAML names must come from one it allows, and when it requires [signed images](/docs/managed-settings#signed-images), the pods start only once each image checks out.

Quayside reads the YAML as Podman does: merge keys (`<<:`) apply, a field matches in any case (`HostNetwork` is `hostNetwork`), and numbers read as YAML 1.1 reads them. A field written twice in one place in different case is refused, since Podman would read only one. **Play** gives Podman the YAML Quayside read and checked, written out again, never the text as you typed it, and doesn't let Podman build an image from a folder beside it.

::shot kube-play-podman-settings | Play Kubernetes YAML naming a field written as HostNetwork, a device resource, a claim backed by a disk and Podman's volumes-from annotation

::shot kube-play-reaching | Play Kubernetes YAML for a pod that uses the host's network, mounts the host's root folder and runs privileged, each listed before it plays

Podman runs a Deployment, DaemonSet or Job as a pod named `<name>-pod`, and names each container `<pod>-<container>`. The play runs in Activity with Podman's output and **Cancel**.

::shot podman-kube-play | What a Deployment makes, read before it plays

::engines Kubernetes YAML: play with a plan of what it makes

**Generate Kubernetes YAML…** in a container's **More** menu or a pod's menu, or **Kubernetes YAML…** on a pod's page, shows what `podman kube generate` writes, as a Pod or a Deployment, with a Service for its ports when you ask. **Copy** or **Save…** it to play elsewhere. Environment variables come along with their values, so read it before you share it.

## Secrets

**Pods** > **Secrets** lists Podman's secrets by name, with their driver and when each was made. **New Secret…** takes a name and the value. The value goes to Podman once, on its standard input, and Quayside keeps no copy: it isn't in Quayside's logs, its call log, Diagnostics, OpenTelemetry or error messages, and Quayside never shows it again. Podman's default file driver stores secrets unencrypted in Podman's storage, which on Windows and macOS is inside the Podman machine.

::shot podman-secret | A secret's value, typed once

The Run dialog's **Secrets** section gives a new container a secret by name, as a file in `/run/secrets/<name>` or at a path you choose, or as an environment variable. A secret whose name can't be a variable's, such as `db-password`, needs one: `DB_PASSWORD`. **Edit…** on a container keeps the secrets it gets as files. Podman doesn't report the ones it gets as variables, so add those again when you edit it.

::engines Secrets: create, list, remove

## systemd units

Quadlet turns a unit file into a systemd service that runs a container, starts it at login or at boot, and restarts it the way its restart policy says, whether Quayside is open or not.

| Podman | Units |
|---|---|
| Rootless, on Linux | Your user's, in `~/.config/containers/systemd`, run by `systemctl --user`. They run while you're logged in, or always after `loginctl enable-linger` |
| Rootful, on Linux | The system's, in `/etc/containers/systemd`. Quayside writes them only when it runs as root |
| A Podman machine, on Windows and macOS | Inside the machine: the system's, in `/etc/containers/systemd`, when the machine is rootful, as the machines Quayside makes are. Otherwise the machine user's, in `~/.config/containers/systemd` |

**Pods** > **systemd Units** lists the units with a lamp for each service: *Active*, *Starting*, *Stopping*, *Failed* with how its last run ended, *Inactive*, or *Not loaded* when Quadlet made no service from the file because it has a mistake. A unit's **More actions** menu has **Start** or **Stop**, **Restart**, **View Unit File…** and **Remove…**. Remove stops the service, which removes the container it runs, and deletes the file.

**Run as systemd Service…** in a container's **More** menu, or **New Unit from a Container…** on the tab, shows the `.container` file Quayside writes, where it goes, and anything about the container a unit can't hold. **Start it at login** (at boot for system units, or when the machine starts) has systemd start it on its own. **Run it as a service now** stops the container, renames it `<name>-before-quadlet`, and starts the service, which runs a new container with the original name. If the service doesn't start, Quayside shows systemd's log for it and puts the container back. The tab offers **Remove the Original** once the service works.

::shot podman-quadlet | The unit Quayside writes for a container, before it writes it

::shot podman-units | Units with the state of their services

Without systemd, such as in a Podman machine that runs without it, the tab says why and **Run as systemd Service…** says *Needs systemd*.

::engines systemd units with Quadlet

## Checkpoint and restore

Rootful Podman on Linux with the `criu` package installed can save a running container's memory and processes to disk. **Checkpoint…** in its **More** menu stops it once it's saved, unless you choose **Leave it running**, and **Also save it to a file** writes a `.tar.gz` to restore on another computer. **Restore…** starts it again from its last checkpoint, or makes a new container from a file.

Elsewhere both menu items are off and say why: Podman is rootless (CRIU needs root), CRIU isn't installed, or Podman runs in a machine, as on Windows and macOS, where there's no CRIU.

::engines Checkpoint and restore with CRIU

## Remote engines

Pods, Kubernetes YAML and secrets work the same with Podman on a [remote engine](/docs/engines#remote-engines). YAML you play goes to its host over the SSH connection, never as a file. **Run as systemd Service…** and **Checkpoint…** are off there and say why: Quayside writes units and checkpoints only for Podman on this computer or in its machine, so do those on the host itself.

## Agents and the command line

The `podman` toolset of the [MCP server](/docs/mcp-server) lists pods and secrets and writes Kubernetes YAML for a container or pod. Starting, stopping and restarting a pod, and playing YAML, wait for you to approve; for YAML you see what it makes first. Agents can't play YAML that reaches past its pods into this computer, the settings listed above, and can't make a secret: Quayside refuses YAML with a Secret in it from an agent, since the value would pass through its call log.

`quayside pods` lists the pods with their status, containers and ports, and `quayside pods <pod>` shows one ([command line](/docs/command-line)).
