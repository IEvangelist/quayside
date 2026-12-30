---
title: Kubernetes apps
description: See the apps on a Kubernetes cluster beside your Compose apps, run a local k3s cluster on Windows, macOS or Linux, watch CPU and memory, and upgrade, roll back and install Helm releases.
share: Kubernetes apps beside Compose apps, a local cluster on any OS, and Helm releases you can review before changing
---

Apps running on a Kubernetes cluster (kind, k3d, minikube, Docker Desktop's or Rancher Desktop's cluster, or a remote one) show on the [Apps](/docs/apps) page beside your Compose apps, marked *Kubernetes*. Their pages have the same graph, roles and merged logs as a Compose app, plus their pods, Services, claims and the events Kubernetes reports. A Compose app can go to a cluster too: [Compose to Kubernetes](/docs/compose-to-kubernetes) converts it and says what changes on the way.

## Setting it up

Quayside works with Kubernetes through `kubectl`: the one on your PATH, or a copy **Get kubectl** in Settings > Kubernetes downloads (a pinned release, checked against its checksum). It reads your kubeconfig as kubectl does (including `KUBECONFIG`), and changes it only to add or remove the `quayside` context of its own cluster.

On the Apps page, select **Kubernetes** in the header and choose a **Context** and a **Namespace** (or **All namespaces**). Quayside remembers the choice. The button then shows the context and namespace, and **Don't show Kubernetes apps** under Context turns them off again.

::shot kube-context | Choosing the context and namespace

### Quayside's cluster

Settings > Kubernetes runs a local k3s cluster for you on Windows, macOS and Linux. **Set Up…** asks where it runs and how:

| Choice | What it sets |
|---|---|
| Where it runs | **In containers** on Docker Engine or Podman, made by k3d: a server, any agents, and a load balancer, each a container. On Windows, also **In a WSL distro of its own**: k3s in a distro named `quayside-k3s`, which works with every engine, WSL Containers included. WSL Containers and Apple's containers can't run the privileged containers k3s needs, and the dialog says so beside the choice |
| k3s version | A release from the table Quayside ships with, each marked Supported, Support ends soon or End of life by the upstream Kubernetes dates |
| Agents | Up to two more nodes, for trying how pods spread across nodes. Containers only |
| Ports | Ports on 127.0.0.1 that Services of type LoadBalancer answer on. Containers only |
| Disk folder | Where the distro's disk goes. WSL distro only |
| Run metrics-server | On by default, for [CPU and memory](#cpu-and-memory) |
| Add the quayside context to your kubeconfig | On by default |

**What will change** lists each download, container, volume, port and file it would touch before anything happens, along with anything that stops it, such as a port another program has. **Set Up** then shows each step as it runs, with how long it took. **Run in Background** leaves it to [Activity](/docs/activity), and **Show Progress** in Settings opens it again.

::shot kube-cluster-setup | Setting up Quayside's cluster in containers on Docker Engine

::engines Quayside's cluster in containers

Every port the cluster publishes binds 127.0.0.1, so nothing outside this computer reaches it. The API server listens on `https://127.0.0.1:6443`, or the next free port from 16443 when something else has 6443. k3d 5.9.0 downloads from GitHub, checked against its pinned checksum, and the engine pulls the k3s image and k3d's helper images by digest. The WSL distro downloads Alpine Linux and k3s (about 85 MB), each checked the same way.

| Setting or action | What it does |
|---|---|
| Add the quayside context to your kubeconfig | Each start puts a `quayside` cluster, user and context in your kubeconfig, so kubectl, Helm and your editor reach the cluster. It goes into the first file `KUBECONFIG` lists, and kubectl's current context changes only when none of the files sets one. The first change keeps a copy of the file beside it as `config.quayside-backup`. A kubeconfig Quayside can't read, or that isn't UTF-8 or UTF-16 text, is left alone |
| Start the cluster with Quayside | Starts it when Quayside opens. The WSL distro stops when Quayside quits either way; containers keep running, like any others |
| Start the cluster when I open Kubernetes | Off by default. When the Kubernetes page finds the cluster stopped, Quayside starts it and the page loads once its API server answers. The same setting sits under **Start Cluster** on that page ([A cluster that doesn't answer](#a-cluster-that-doesnt-answer)) |
| **Stop** | Stops the distro or the cluster's containers, with everything running in the cluster |
| **Reset** | A menu with two choices. **Reset the System…** restarts the distro or the containers, keeping workloads, volumes and loaded images. **Delete Everything…** deletes all of those and starts the cluster empty on the same k3s version |
| **Remove…** | Unregisters the distro, which deletes its disk, or deletes the containers and their volumes. Either way it takes the context out of your kubeconfig |

::shot settings-kubernetes | Quayside's cluster in Settings, with its version, metrics-server and Helm

To run an image you built without pushing it anywhere, choose **Load into Quayside's Cluster** from the image's actions. Quayside copies it into every node, and pods find it when their `imagePullPolicy` is `IfNotPresent` or `Never`.

> [!NOTE]
> With rootless Podman, k3s needs cgroup v2 with the cpu, cpuset and io controllers delegated to your user. [Troubleshooting](/docs/troubleshooting#quaysides-cluster-wont-start-on-rootless-podman) has the commands.

### Versions and upgrades

Settings > Kubernetes shows the cluster's k3s release and where upstream support for its Kubernetes version stands. **Upgrade…** offers the newer releases of the same minor version or the next, since Kubernetes moves one minor version at a time and can't go back. Workloads and data stay, and pods restart:

| Cluster | How it upgrades |
|---|---|
| In containers | Quayside reads the cluster's join token, removes its containers and makes them again on the new k3s with the same volumes and token |
| WSL distro | Quayside downloads the new k3s, checked against its pinned checksum, stops the distro, puts the new k3s in place and starts it again |

Opening the version picker in **Set Up…** asks `update.k3s.io` whether k3s has releases newer than Quayside's table, and says so under the picker. Nothing else checks. Running a newer one takes a newer Quayside.

### From a terminal

[`quayside cluster`](/docs/command-line) does what Settings does with the cluster, from a terminal:

```sh
quayside cluster                                  # where it runs, its state, k3s version and context
quayside cluster setup --agents 1 --ports 8080:80 # says what it makes, asks, then sets it up
quayside cluster upgrade                          # moves it to the newest k3s it can
quayside cluster load web:dev                     # copies an image you built into its nodes
```

`setup` takes `--in containers` or `--in wsl`, `--version` (a whole release, or `1.36` for that version's newest), `--no-metrics` and `--no-context`. `setup`, `upgrade`, `reset` and `remove` say what happens and ask first, unless given `--yes`, and each shows in Activity as it runs. `quayside cluster versions` lists the k3s releases with where upstream support for each stands, without Quayside running.

`quayside cluster` also says when the cluster can't start and why, and what brings it back. `quayside cluster start` makes a cluster's network again before it starts it, the way **Repair** does on the [Kubernetes page](#a-cluster-that-doesnt-answer).

### Other local clusters

kind and k3d run on Docker Engine in WSL, and Quayside reaches them from Windows through WSL's localhost forwarding. Create the cluster inside the distro, then give Windows kubectl its kubeconfig: `kind get kubeconfig --name <cluster>` or `k3d kubeconfig get <cluster>`, saved into a file kubectl reads. k3d writes its server as `https://0.0.0.0:<port>`, which Windows can't connect to, so change it to `127.0.0.1`. The cluster runs only while its distro does; Quayside keeps the distro running while Docker Engine is your engine. kind, k3d and minikube's Docker driver need privileged containers, which WSL Containers can't run, so use Quayside's cluster in its WSL distro there. On Linux, Quayside's Kubernetes tests pass on kind, with Docker Engine or rootless Podman, and on minikube's Docker driver.

A cluster's node image takes 1 to 1.5 GB on the engine's disk. If that drive is nearly full, the engine's disk can't grow and its file system turns read-only, so move the engine's data to a roomier drive from [Storage](/docs/storage#move-data-to-another-drive) first.

Until kubectl and a context are both there, the **Kubernetes** button and the [cluster browser](#the-cluster-browser) show **Set up Kubernetes**, a checklist of what's missing with a button for each step Quayside can do:

| Step | What Quayside offers |
|---|---|
| kubectl | **Get kubectl**, the same download as in Settings |
| A cluster | **Set Up Cluster…** opens the setup of [Quayside's cluster](#quaysides-cluster), and a stopped one has **Start Cluster**. When the engine can't run it, the reason, with the commands for a kind or minikube cluster, ready to copy |

Once Quayside's cluster is running it's picked as the context, unless you'd picked one before. For a cluster you made yourself, select **Check Again** once it works in a terminal, then pick its context.

> [!NOTE]
> With **All namespaces**, Quayside leaves out the namespaces the cluster runs itself in, such as `kube-system`. Choose one of them as the namespace to see it.

## A cluster that doesn't answer

When kubectl can't reach the context Quayside shows, the [cluster browser](#the-cluster-browser) says why in place of its content, and kubectl's own words stay under **Details**. Nothing on the page asks again on a timer while it waits.

For Quayside's own cluster, the page reads the cluster's status once and says what's wrong:

| What's wrong | What the page offers |
|---|---|
| It's stopped. The WSL distro stops when WSL stops idle distros, and at every `wsl --shutdown` or restart of Windows | **Start Cluster**, which shows each step as it runs, as setting up does, and loads the page once the API server answers. Tick **Start it when I open Kubernetes** under it and the page starts the cluster on its own next time |
| Its network, `k3d-quayside`, was removed, as `docker network prune` removes a stopped cluster's | **Repair** makes the network again as k3d made it (a bridge labeled `app=k3d`), connects the cluster's containers to it and starts the cluster. What the cluster stores stays |
| A container or volume of it is gone | The page lists them. **Reset Cluster…** says what's lost and, once you confirm, makes the cluster again, empty, with the k3s version, nodes and ports it was set up with |
| Its WSL distro was unregistered, and its disk with it | **Set Up Again…** opens the setup for a new cluster |

::shot kube-recovery-stopped | Quayside's cluster stopped, with Start Cluster and the setting under it

::shot kube-recovery-starting | Starting Quayside's cluster, each step with its lamp and time

::shot kube-recovery-network | A cluster in containers whose network a prune took, with Repair

For a context Quayside didn't make, the page says what kubectl's error means, with **Try Again** and **Switch Context**:

| kubectl couldn't | What the page says |
|---|---|
| Connect, because nothing listens | Nothing answers at the address. The cluster may be stopped, or the context points at an old address |
| Get an answer in time | The address didn't answer in time. The cluster may be busy or starting, or this network can't reach it |
| Find a route to the address | The cluster may be on a network this computer isn't connected to, such as a VPN |
| Trust the cluster's certificate | A cluster that was made again needs a fresh kubeconfig from the tool that made it |
| Sign in | The cluster refused the context's credentials, or they expired. Sign in again with the tool that made the context, such as `az`, `aws` or `gcloud` |
| Resolve the cluster's name | The cluster may be gone, or it's only reachable on another network |

::shot kube-recovery-refused | Another context that refuses connections, with kubectl's words under Details

The [Apps](/docs/apps) page says the same in its Kubernetes notice, with **Open Kubernetes**. The command palette offers **Start Quayside's Cluster** while the cluster is stopped.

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
| Logs | Every container in every pod, merged in time order and filterable like any log. With [alert rules](/docs/container-details#alert-rules) on in Labs, **Rules** makes a rule that follows them, and the pods a rollout brings |
| Events | Warning events about the app's objects, newest first |
| Services | Each Service's ports and the workloads it selects, with **Forward to This PC** |
| Storage | Its PersistentVolumeClaims: status, size, storage class and who mounts them |

**Diagnose** appears while the app isn't fully running and sends the workloads, pods, events and the last lines of the containers in trouble to the [AI assistant](/docs/ai). A container that keeps crashing, runs out of memory, can't pull its image or can't be scheduled also shows up in [Insights](/docs/insights), with the cluster's events as evidence and **View Events** to open the app's Events tab.

While an app's page or the Apps page shows, Quayside keeps one `kubectl get pods --watch` on the namespace, or on every namespace for Apps, and reads the app again when a pod changes. After a quiet stretch it reads at once; while pods keep changing, at most every 15 seconds on an app's page and every 20 on Apps. With no pod changing it reads once a minute, for changes that leave the pods alone, such as a new Service. When Quayside can't watch the pods, the page reads every 20 seconds instead, or every 30 on Apps. Leaving the page, hiding the window or **Pause Live Updates** stops the watch.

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

## CPU and memory

With a metrics API in the cluster (`metrics.k8s.io`, which metrics-server serves), the cluster browser's Node and Pod lists add CPU and Memory columns: CPU in millicores, memory in MiB or GiB, a node's share of what it can allocate, and a line of each one's readings since the list opened. A Kubernetes app's Workloads tab shows each workload's CPU and memory, its pods' added together.

::shot kube-metrics | Pods with their CPU and memory

Quayside reads them every 15 seconds, as often as metrics-server does, and only while one of those views shows. A hidden window reads nothing. A cluster without the API says so and checks again once a minute.

**Run metrics-server** in Settings > Kubernetes runs metrics-server v0.9.2 in the `kube-system` namespace of Quayside's cluster, pinned by digest, and asks for about 70 MB of memory. On Quayside's own cluster the Node and Pod lists offer **Turn On** as well. For another cluster, install metrics-server in it.

## Helm

**Releases**, under Helm in the cluster browser's kinds, lists the cluster's Helm releases from the Secrets Helm 3 and 4 keep for each one. Select a release to see it:

| Tab | Shows |
|---|---|
| History | Every revision, newest first: its status, chart, app version, when it changed and what Helm said, with a Roll Back button on each earlier one |
| Values | **Yours**, the values the release was given, or **Computed**, every value the chart rendered with |
| Manifest | The objects the release made, with each Secret's values replaced by their size |
| Notes | The chart's notes, when it has some |

Reading releases needs no `helm`. Changing one does: Quayside uses Helm 4.3.3, which **Get Helm** downloads from get.helm.sh checked against its pinned checksum, or a `helm` 3.13 or newer on your PATH.

| Action | What it does |
|---|---|
| **Upgrade…** | Choose the chart, a version and the values. Helm doesn't record which repository a release came from, so Quayside suggests the chart of that name in your repositories. Values are checked against the chart's `values.schema.json`, and rendered, as you type. **Review Changes** renders the upgrade with a server-side dry run, so the cluster's validation and admission apply, and shows each object it would change, add or remove as a diff. **Upgrade** then runs `helm upgrade` |
| **Roll Back…** | Choose an earlier revision and see what going back changes. Helm then makes a new revision from it |
| **Uninstall…** | Asks first, then deletes the objects the release made and its history. Claims a StatefulSet made stay, with their data |
| **Install Chart…** | Search Artifact Hub, or type a chart from your repositories (`repo/chart`), an `oci://` reference or a URL. When Helm doesn't have the chart's repository, **Add Repository** adds it. Then choose a name, a namespace, a version and the values, and see what the chart makes before **Install** |
| **Repositories…** | Adds and removes Helm's repositories, and **Update All** fetches their indexes again |

::shot helm-upgrade-diff | Reviewing a Helm upgrade before it happens

::engines Helm: history

Each change runs as a job in [Activity](/docs/activity) with Helm's output. Searching Artifact Hub sends what you type to artifacthub.io; nothing else in Quayside contacts it.

## Agents

The [MCP server](/docs/mcp-server) lists Kubernetes apps in `list_apps` with ids like `k8s/shop/web`, and `get_app`, `get_logs`, `restart_app`, `restart_service` and `remove_app` take them. `scale_workload` sets a Deployment's or StatefulSet's replicas, after asking you. They use the context and namespace chosen on the Apps page.

Its `kubernetes` toolset adds `helm_list`, `helm_history` and `get_metrics` for the same context. `helm_upgrade` and `helm_rollback` show you the diff from a dry run and ask first, every time.
