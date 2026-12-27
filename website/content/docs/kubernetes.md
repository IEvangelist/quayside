---
title: Kubernetes apps
description: See the apps on a Kubernetes cluster beside your Compose apps, with the same graph, roles and logs, and restart, scale, delete, port-forward and open a shell from Quayside.
share: Kubernetes apps beside Compose apps, with the same graph, roles and logs
---

Apps running on a Kubernetes cluster (kind, k3d, minikube, Docker Desktop's or Rancher Desktop's cluster, or a remote one) show on the [Apps](/docs/apps) page beside your Compose apps, marked *Kubernetes*. Their pages have the same graph, roles and merged logs as a Compose app, plus their pods, Services, claims and the events Kubernetes reports.

## Setting it up

Quayside works with Kubernetes through `kubectl`: the one on your PATH, or a copy **Get kubectl** in Settings > Kubernetes downloads (a pinned release, checked against its checksum). It reads your kubeconfig as kubectl does (including `KUBECONFIG`), and changes it only to add or remove the `quayside` context of its own cluster.

On the Apps page, select **Kubernetes** in the header and choose a **Context** and a **Namespace** (or **All namespaces**). Quayside remembers the choice. The button then shows the context and namespace, and **Don't show Kubernetes apps** under Context turns them off again.

::shot kube-context | Choosing the context and namespace

### Quayside's cluster

Settings > Kubernetes runs a single-node k3s cluster for you. **Set Up…** asks for a folder for its disk, downloads Alpine Linux and k3s (about 85 MB, each checked against a pinned checksum), and creates a WSL distro named `quayside-k3s` there. It starts in a few seconds and listens on `https://127.0.0.1:6443`, or the next free port from 16443 when something else has 6443. It works with every engine, WSL Containers included.

::shot settings-kubernetes | Quayside's cluster, running with its disk on D:

| Setting or action | What it does |
|---|---|
| Add the quayside context to your kubeconfig | On by default. Each start puts a `quayside` cluster, user and context in your kubeconfig, so kubectl, Helm and your editor reach the cluster. It goes into the first file `KUBECONFIG` lists, and kubectl's current context changes only when none of the files sets one. The first change keeps a copy of the file beside it as `config.quayside-backup`. A kubeconfig Quayside can't read, or that isn't UTF-8 or UTF-16 text, is left alone |
| Start the cluster with Quayside | Starts it in the background when Quayside opens. It stops when Quayside quits either way |
| **Stop** | Terminates the distro, with everything running in the cluster |
| **Reset** | A menu with two choices. **Reset the System…** stops the quayside-k3s distro and starts k3s again, keeping workloads, volumes and loaded images. **Delete Everything…** deletes the cluster's workloads, volumes and loaded images, and starts it empty |
| **Remove…** | Unregisters the distro, which deletes its disk, and takes the context out of your kubeconfig |

To run an image you built without pushing it anywhere, choose **Load into Quayside's Cluster** from the image's actions. Pods find it when their `imagePullPolicy` is `IfNotPresent` or `Never`.

### Other local clusters

kind and k3d run on Docker Engine in WSL, and Quayside reaches them from Windows through WSL's localhost forwarding. Create the cluster inside the distro, then give Windows kubectl its kubeconfig: `kind get kubeconfig --name <cluster>` or `k3d kubeconfig get <cluster>`, saved into a file kubectl reads. k3d writes its server as `https://0.0.0.0:<port>`, which Windows can't connect to, so change it to `127.0.0.1`. The cluster runs only while its distro does; Quayside keeps the distro running while Docker Engine is your engine. kind, k3d and minikube's Docker driver need privileged containers, which WSL Containers can't run, so use Quayside's cluster there. On Linux, Quayside's Kubernetes tests pass on kind, with Docker Engine or rootless Podman, and on minikube's Docker driver.

A cluster's node image takes 1 to 1.5 GB on the engine's disk. If that drive is nearly full, the engine's disk can't grow and its file system turns read-only, so move the engine's data to a roomier drive from [Storage](/docs/storage#move-data-to-another-drive) first.

Until kubectl and a context are both there, the **Kubernetes** button and the [cluster browser](#the-cluster-browser) show **Set up Kubernetes**, a checklist of what's missing with a button for each step Quayside can do:

| Step | What Quayside offers |
|---|---|
| kubectl | **Get kubectl**, the same download as in Settings |
| A cluster | On Windows, **Set Up Cluster** makes [Quayside's cluster](#quaysides-cluster) with its disk in Quayside's data folder, or **Choose Folder…** puts it elsewhere. A stopped one has **Start Cluster**. Elsewhere, the commands for a kind or minikube cluster, ready to copy |

Once Quayside's cluster is running it's picked as the context, unless you'd picked one before. For a cluster you made yourself, select **Check Again** once it works in a terminal, then pick its context.

> [!NOTE]
> With **All namespaces**, Quayside leaves out the namespaces the cluster runs itself in, such as `kube-system`. Choose one of them as the namespace to see it.

## Which objects make an app

Quayside reads Deployments, StatefulSets, DaemonSets, Jobs, Pods, Services and PersistentVolumeClaims, and groups the workloads into apps by their labels, in this order:

| First found | App name |
|---|---|
| `app.kubernetes.io/part-of` | Its value |
| `app.kubernetes.io/instance` | Its value |
| Helm's `meta.helm.sh/release-name` annotation | The release name |
| None of these | The namespace's name: the rest of the namespace is one app |

Labels on the workload or on its pod template both count. Services and claims join the app of the workloads they select or mount; on their own they don't make an app. Jobs a CronJob starts aren't listed.

::diagram k8s-app-name | The first label found names the app

## Roles and status

Each workload's pod template sets its containers' roles, as Compose apps have them:

| Role | From |
|---|---|
| Main | The container `kubectl.kubernetes.io/default-container` names, or the first in `containers` |
| Sidecar | The other `containers`, and `initContainers` with `restartPolicy: Always` (native sidecars) |
| Init | The other `initContainers`, and every container of a Job, which runs to completion |

A container's state is the worst of it across the workload's pods. The app is running when every main and sidecar container is ready and every init step completed, the same rule as for Compose. When it isn't, the page says why, from what the pods and events report:

| You see | It means |
|---|---|
| *ImagePullBackOff* | The image can't be pulled; the message says what the registry answered |
| *CrashLoopBackOff* | The container keeps exiting; its exit code and restarts are shown, and its logs say why |
| *OOMKilled* | It ran out of memory at its limit |
| *Can't be scheduled* | No node can take the pod, with the scheduler's reason |
| *Scaled to 0* | The workload has no replicas, so the app reads Stopped |

Readiness and liveness probe failures show as the container's health, with the probe's message.

::shot kube-app-workloads | payments: its worker was killed for running out of memory

## The app's page

::shot kube-app-graph | The shop app on kind: an init container and two sidecars around web, and the database's claim

| Tab | Shows |
|---|---|
| Graph | Containers by role: init steps in order before the main container, sidecars under it |
| Workloads | Each workload with its kind, ready replicas, containers and pods, and its actions |
| Logs | Every container in every pod, merged in time order and filterable like any log |
| Events | Warning events about the app's objects, newest first |
| Services | Each Service's ports and the workloads it selects, with **Forward to This PC** |
| Storage | Its PersistentVolumeClaims: status, size, storage class and who mounts them |

**Diagnose** appears while the app isn't fully running and sends the workloads, pods, events and the last lines of the containers in trouble to the [AI assistant](/docs/ai). A container that keeps crashing, runs out of memory, can't pull its image or can't be scheduled also shows up in [Insights](/docs/insights), with the cluster's events as evidence and **View Events** to open the app's Events tab.

## Actions

Every action runs as a job in [Activity](/docs/activity), where you can follow kubectl's output or cancel it:

| Action | What it does |
|---|---|
| **Restart** | Rolls out new pods for each Deployment, StatefulSet and DaemonSet (`kubectl rollout restart`). Each workload also has its own |
| **Scale** | Sets a Deployment's or StatefulSet's replicas. 0 stops its pods and keeps the workload |
| **Delete** | Removes a workload, or the whole app's workloads and Services. Claims and their data stay |
| **Apply Manifest…**, **Apply Folder…** | Under the **Kubernetes** button: `kubectl apply` on a file or a folder, in the chosen namespace |
| **Logs**, **Open Shell** | On a container: its logs, or a shell (`kubectl exec`) in a new Shell tab |
| **Forward to This PC** | On a Service port, or **Forward** and the port on a running pod in the Workloads tab: forwards a free port on 127.0.0.1 to it. The graph shows the port, **Open in Browser** opens it, and the forward runs until you stop it or quit Quayside |

Quayside asks the cluster (`kubectl auth can-i`) which of these your account may do when you open an app, and turns off the rest with the reason. Anything the account can't list is reported on the Apps page as the API server said it.

## The cluster browser

**Kubernetes** in the sidebar lists everything the cluster serves, not only what makes an app: every kind the API server lists, grouped as Workloads, Network, Config, Storage, Access, Cluster and Custom resources (so CRDs like cert-manager's Certificate show up), plus the cluster's Helm releases. It uses the context and namespace chosen with the **Kubernetes** button.

::shot kube-browser | Deployments on a kind cluster, with each one's status and ready replicas

Choose a kind to see its objects with the status and detail `kubectl get` would show: ready replicas for workloads, a pod's waiting reason, restarts and node, a Service's type and cluster IP, a node's Ready condition and version, and the Ready condition of custom resources. Select an object to open it:

| Tab | Shows |
|---|---|
| YAML | The object as YAML, without the server's managed fields. A Secret's values stay hidden until you select **Show Values** |
| Describe | `kubectl describe`, as it prints it |
| Events | Events about the object, newest first |

::shot kube-browser-object | The web Deployment's YAML, ready to edit

**Edit** turns the YAML into a text box. **Review Changes** sends it to the cluster as a server-side dry run, so the cluster's defaults, validation and admission all apply but nothing is stored, and shows what would change as a diff. **Apply** then replaces the object. If someone changed it since you opened it, the cluster refuses and nothing is overwritten. **Delete…** removes the object after you confirm; what owns it, like a Deployment for its pods, may create it again.

Helm releases come from the Secrets Helm 3 keeps for each one, so Quayside needs no `helm` command: each release's chart and version, app version, revision, status and when it last changed.

## Agents

The [MCP server](/docs/mcp-server) lists Kubernetes apps in `list_apps` with ids like `k8s/shop/web`, and `get_app`, `get_logs`, `restart_app`, `restart_service` and `remove_app` take them. `scale_workload` sets a Deployment's or StatefulSet's replicas, after asking you. They use the context and namespace chosen on the Apps page.
