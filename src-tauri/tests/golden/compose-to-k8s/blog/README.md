# blog for Kubernetes

Quayside made these manifests from docker-compose.yml. Apply them from this folder with `kubectl apply -k .`, or deploy the app from Quayside, which shows what changes in the cluster before it changes anything.

## What changes

| Lamp | Feature | What happens | Choice |
|---|---|---|---|
| Check | Ports | mysql's port: mysql declares no ports, so Quayside gave its Service port 3306: that's where mysql usually listens. In Compose, every port is open between containers; a Service only passes on the ports it lists. |  |
| Changes | Start order | Start order: In Compose, ghost waits until mysql is healthy. Kubernetes starts every workload at once, so Quayside adds init containers that wait until mysql:3306 accepts connections. A Service sends traffic only to ready pods, so waiting on a port also waits for its health check. | Wait in init containers |
| Changes | Published ports | Published ports: In Compose, ghost publishes 2368 on this PC. In the cluster, each is reachable by name at its container's port: ghost:2368. Nothing is published outside the cluster. Forward a port from the app's page in Quayside, or with kubectl port-forward, to reach one from this PC. | Inside the cluster only |
| Changes | Health checks | Health checks: mysql's check runs mysqladmin ping -h localhost in the container. Each becomes a readiness probe: a pod gets traffic only while it passes, as Compose's healthy status gates depends_on. Kubernetes doesn't restart a container for failing it, and neither does Compose. | Readiness probes |
| Changes | Volumes | The content volume: ghost keeps its data in content. It becomes a claim template of the ghost StatefulSet, so each replica gets a claim of its own, starting with content-ghost-0. Kubernetes needs a size for each claim, which Compose volumes don't have: it asks for 1Gi. | 1 GiB |
| Changes | Volumes | The db volume: mysql keeps its data in db. It becomes a claim template of the mysql StatefulSet, so each replica gets a claim of its own, starting with db-mysql-0. Kubernetes needs a size for each claim, which Compose volumes don't have: it asks for 1Gi. | 1 GiB |
| Changes | Credentials | Credentials: These look like credentials, so they go in Secrets rather than the manifests: ghost's database__connection__password and mysql's MYSQL_ROOT_PASSWORD and MYSQL_PASSWORD. Saving the folder writes the Secrets to secrets.yaml, which .gitignore keeps out of git. | Move them into Secrets |

## Files

| File | What it holds |
|---|---|
| `kustomization.yaml` | Lists the files below and puts their objects in the `blog` namespace |
| `namespace.yaml` | Namespace blog |
| `ghost.yaml` | Service ghost, StatefulSet ghost |
| `mysql.yaml` | Service mysql, StatefulSet mysql |
| `secrets.yaml` | Secret ghost-credentials, Secret mysql-credentials |
| `.gitignore` | Keeps `secrets.yaml` out of git |

`secrets.yaml` holds the app's Secrets, values and all, so `.gitignore` keeps it out of git. Make it on each machine that applies the folder, or keep the Secrets in a store of your own.

Rows marked Check are worth a look before you apply: they may not work as they do in Compose.
