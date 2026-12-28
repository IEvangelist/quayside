---
title: Compose to Kubernetes
description: Turn a Compose app into Kubernetes objects, read what each Compose feature becomes and choose how, deploy with a dry-run diff first, or save a Kustomize folder.
share: A Compose app as Kubernetes objects, with every change in meaning spelled out before you deploy
---

**Preview for Kubernetes** turns a [Compose app](/docs/apps) into the Kubernetes objects that would run it: Deployments, StatefulSets, Services, ConfigMaps, Secrets, claims and NetworkPolicies. Compose and Kubernetes don't mean the same thing by start order, bind mounts or published ports, so the preview lists every place where the meaning changes, says what Quayside did about it, and lets you choose another way. From there you can deploy the app to a cluster, after seeing what the deploy would change, or save the objects as a Kustomize folder for git and your own pipeline.

Open it from an app's page with the ship wheel button in its header, from **Preview for Kubernetes…** in an app's row menu on the Apps page, or with **Preview ‹app› for Kubernetes…** in the [command palette](/docs/command-palette) while the app is on screen. It reads the app's compose file, its `.env` and the files its bind mounts and env files name. It changes nothing until you deploy or save.

::shot compose-to-k8s-preview | Preview for Kubernetes on the shop app for kind-quayside: one item to check first, then what works differently, each with its choice

## Cluster and namespace

**Cluster** picks where the app would run: Quayside's own cluster (see [Kubernetes apps](/docs/kubernetes#quaysides-cluster)) or a context in your kubeconfig. The choice matters for images built on this computer. Quayside's cluster can take them straight from the engine, with no registry; any other cluster has to pull them, so they need a registry it reaches.

**Namespace** is where every object goes, the app's name unless you change it. Kubernetes takes lowercase letters, digits and dashes, up to 63 characters, and the field says so when a name doesn't fit; Deploy and Save wait until it does.

## The report

The report has an item for each Compose feature whose meaning changes, grouped by its lamp:

| Lamp | What it means |
|---|---|
| Check | Worth a look before you deploy: it may not work as it does in Compose, such as a port Quayside guessed or images the cluster can't reach yet |
| Changes | It works in a known, different way, such as init containers in place of `depends_on` |
| Left out | Kubernetes has no equivalent, such as `develop.watch` rules |
| Kept | It carries over as it is, such as `extra_hosts` |

Each item says what Compose does, what Kubernetes does instead and why, and names the services it's about. An item with a choice has it on the right: pick another option and the preview converts again. **Use Quayside's Choices** puts every pick back.

| Compose | In Kubernetes | Choices |
|---|---|---|
| Services | A Deployment for each, or a StatefulSet for a service that keeps its data in a volume of its own, with a claim per replica | |
| Ports | A Service for each workload with ports. A service that declares none gets a port from a connection string another service uses, from its health check, from the image's `EXPOSE` or from the usual port for its image, marked Check | |
| Published ports | Reachable inside the cluster by name, at the container's port | Inside the cluster only, NodePort on every node, or LoadBalancer on the same ports |
| `depends_on` | Init containers that wait until each port it depends on accepts connections, since Kubernetes starts every workload at once | Wait in init containers, or start everything at once |
| Health checks | Readiness probes: `curl` and `wget` checks of `localhost` become HTTP probes, the rest run in the container | Readiness probes, or readiness and liveness probes |
| Bind mounts | A cluster can't see this computer's files | Copy into a ConfigMap, start empty, mount the node's path, or leave it out |
| Named volumes | Claims, 1 GiB unless you pick another size; a volume two services share becomes one claim | 1, 5 or 20 GiB |
| `environment` and `env_file` | Values that look like credentials (a password, a token, a URL with a password in it) go in Secrets, the rest in the manifests or a ConfigMap | Move them into Secrets, or keep them in the manifests |
| Networks | A NetworkPolicy for each, so pods take connections only from pods on a network they share | Keep them apart, or one network for all |
| Images built here | Named as `docker compose` names them | Copy into Quayside's cluster, push to a registry, or use the names as they are |
| `init` and `network_mode: service:` | [Init steps](/docs/apps#init-and-sidecar-containers) become init containers in the pod of each service that waits on them, and sidecars join the pod of the service they share a network with | Run as init containers, or as a Job |
| `deploy.resources` and `deploy.replicas` | Limits, and the replica count | |
| Aliases, `restart`, profiles, `extra_hosts`, devices and privileged mode | Each says what carries over and what doesn't | Profiles can be included |
| [`models`](/docs/local-models#models-in-compose-files) | Nothing in the cluster serves them, so the item, marked Check, names the services that use them and the variables to set once a model server runs there | |

## Services beside their objects

**Services and their objects** has a tab for each service. On the left is the service as the compose file writes it; on the right, the objects it becomes, one at a time, with the file each goes in. The notes above them are the report's items about that service, and each one jumps to its item. The other way works too: the service names under a report item open that service's tab.

::shot compose-to-k8s-services | The web service's compose.yaml beside its Deployment, Service, ConfigMaps and NetworkPolicy

## Deploy

**Deploy to ‹cluster›…** never changes anything until you've seen what it would change. It first asks the cluster:

- When the namespace is there, the API server checks every object with a server-side dry run, and the dialog shows each object as changed, added or removed against what's there, with the diff. Objects an earlier deploy made that the app no longer has are listed as removed.
- When it isn't there yet, nothing in it can be checked, so the dialog shows every object as added, as Quayside wrote it, and says so.

Above the diff, **What deploying does** lists each step in order, and items marked Check come first as a reminder, each a link back to its item. **Deploy to ‹cluster›** then runs as a job in [Activity](/docs/activity):

1. Builds any image the engine doesn't have yet, from the compose file's `build` section.
2. Copies built images into Quayside's cluster, or tags and pushes them to your registry.
3. Deletes and makes again any Job that changed, since a Job can't change once it's made.
4. Applies every object with a server-side apply, owned by the field manager `quayside`.
5. Deletes what an earlier deploy made that the app no longer has: Deployments, StatefulSets, Jobs, Services, ConfigMaps, Secrets and NetworkPolicies labeled as the app's and managed by Quayside. Claims and namespaces stay, with your data.
6. Restarts workloads whose images it copied or pushed, so they run the new image.
7. Waits up to 3 minutes for every workload to be ready.

When it's done, **View App** opens the app on the [Apps page](/docs/kubernetes), where it shows as a Kubernetes app. A workload that isn't ready in time is named, and its pods and events say why. The dry run is kept for 15 minutes; after that, Deploy asks the cluster again.

::engines Compose to Kubernetes

::shot compose-to-k8s-deploy | Deploying shop to a cluster that has an older shop: 1 changed and 1 removed, the steps, and the item to check first

## Save as a Kustomize folder

**Save as Kustomize Folder…** asks where, then writes:

| File | What it holds |
|---|---|
| `kustomization.yaml` | The files below and the namespace |
| `namespace.yaml` | The Namespace, unless it's `default` or one of Kubernetes' own |
| `‹service›.yaml` | Each workload with its Service, ConfigMaps and claims |
| `network-policies.yaml` | The NetworkPolicies, when there are any |
| `secrets.yaml` | The Secrets, values and all |
| `.gitignore` | Keeps `secrets.yaml` out of git |
| `README.md` | What changes, as the report says it, and what each file holds |

`kubectl apply -k .` from the folder applies it. When the folder has files that differ from what Quayside would write, it names them and asks before replacing them; files that are the same are left alone. On macOS and Linux, `secrets.yaml` is readable only by you.

## From a terminal

`quayside convert` prints the report for the compose file in the folder you're in, or for an app by name, a compose file or a folder:

```text
> quayside convert shop --choose ports=load-balancer --out k8s
shop in the shop namespace: 21 objects. 0 to check, 13 that change, 1 left out, 0 kept.

Changes  Start order
  In Compose, web waits until api starts, … Quayside adds init containers that wait until api:3000, db:5432 and cache:6379 accept connections. …
  --choose start-order=<*wait|none>
…
Saved kustomization.yaml, namespace.yaml, web.yaml, … in C:\src\shop\k8s.
```

| Option | What it does |
|---|---|
| `--out <folder>` | Saves the Kustomize folder there, asking before replacing a file |
| `--choose <item=option,...>` | Picks options by the ids the report prints after `--choose` |
| `--namespace <namespace>` | The namespace, the app's name otherwise |
| `--context <context>` | The cluster it's for: `quayside` for Quayside's own, or a kubectl context |
| `--registry <registry>` | Where `builds=push` pushes images, like `ghcr.io/you` |
| `--deploy` | Deploys to `--context`: prints what the dry run says changes, asks, then deploys |
| `--yes` | Replaces files or deploys without asking |
| `--json` | The conversion, and what was saved or deployed, as JSON |

Converting reads files only, so it works without Quayside running unless you name an app; `--deploy` asks Quayside, which checks with the cluster first. [Command line](/docs/command-line) has the exit codes.

## For agents

The `convert` toolset of the [MCP server](/docs/mcp-server) has `convert_to_kubernetes`, which returns the report with each item's options, the objects and the files. Given a context, it also returns a `deploy_id` for that conversion and its choices, and `deploy_to_kubernetes` deploys it, so the agent deploys what it was shown. A `deploy_id` lasts 15 minutes. Deploying shows you the dry run's diff, object by object, and asks every time; it never offers to allow it for the session.

## Limits

- It converts the Compose features [Quayside runs apps with](/docs/apps#compose-files-quayside-reads). Settings Quayside skips in the compose file are skipped here too, and listed on the app's page.
- A Secret's values never leave your computer except to the cluster you deploy to: the window and the dry run show their sizes, and the saved `secrets.yaml` is kept out of git, not encrypted.
- It doesn't watch files. Keep developing with the Compose app, and deploy again to update the cluster.
- It makes plain manifests, not a Helm chart.
