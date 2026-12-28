# shop for Kubernetes

Quayside made these manifests from compose.yaml. Apply them from this folder with `kubectl apply -k .`, or deploy the app from Quayside, which shows what changes in the cluster before it changes anything.

## What changes

| Lamp | Feature | What happens | Choice |
|---|---|---|---|
| Check | Images built here | Images built on this PC: api and worker are built from source here, as shop-api:latest and shop-worker:latest. A cluster pulls its images, so they have to reach it. The manifests name them as they are, so the cluster has to find them in a registry it already reaches. | Use the names as they are |
| Changes | Start order | Start order: In Compose, web waits until api starts, api waits until db and cache are healthy and worker waits until db and cache are healthy. Kubernetes starts every workload at once, so Quayside adds init containers that wait until api:3000, db:5432 and cache:6379 accept connections. A Service sends traffic only to ready pods, so waiting on a port also waits for its health check. | Wait in init containers |
| Changes | Bind mounts | web mounts ./web/nginx.conf: A cluster can't see this PC's files, so Quayside copies ./web/nginx.conf into a ConfigMap and mounts it at /etc/nginx/conf.d/default.conf. Edits on this PC reach the pod when you deploy again. | Copy into a ConfigMap |
| Changes | Bind mounts | web mounts ./web/public: A cluster can't see this PC's files, so Quayside copies ./web/public into a ConfigMap and mounts it at /usr/share/nginx/html. Edits on this PC reach the pod when you deploy again. | Copy into a ConfigMap |
| Changes | Published ports | Published ports: In Compose, api publishes 3000 and web publishes 8080 (port 80) on this PC. In the cluster, each is reachable by name at its container's port: api:3000 and web:80. Nothing is published outside the cluster. Forward a port from the app's page in Quayside, or with kubectl port-forward, to reach one from this PC. | Inside the cluster only |
| Changes | Ports | cache's port: cache declares no ports, so Quayside gave its Service port 6379: api's REDIS_URL connects to it there. In Compose, every port is open between containers; a Service only passes on the ports it lists. |  |
| Changes | Ports | db's port: db declares no ports, so Quayside gave its Service port 5432: api's DATABASE_URL connects to it there. In Compose, every port is open between containers; a Service only passes on the ports it lists. |  |
| Changes | Health checks | Health checks: api's check fetches http://localhost:3000/health, which the kubelet fetches itself. db's check runs pg_isready -U shop -d shop in the container. cache's check runs redis-cli ping in the container. Each becomes a readiness probe: a pod gets traffic only while it passes, as Compose's healthy status gates depends_on. Kubernetes doesn't restart a container for failing it, and neither does Compose. | Readiness probes |
| Changes | Networks | Networks: Compose keeps backend and frontend apart: web and worker share no network, so they can't reach each other. Quayside adds a NetworkPolicy for each, so a pod takes connections only from pods on a network it shares, and published ports from anywhere. Clusters enforce them only when their network plugin does; k3s does. | Keep them apart (NetworkPolicies) |
| Changes | Volumes | The pgdata volume: db keeps its data in pgdata. It becomes a claim template of the db StatefulSet, so each replica gets a claim of its own, starting with pgdata-db-0. Kubernetes needs a size for each claim, which Compose volumes don't have: it asks for 1Gi. | 1 GiB |
| Changes | Volumes | The redis-data volume: cache keeps its data in redis-data. It becomes a claim template of the cache StatefulSet, so each replica gets a claim of its own, starting with redis-data-cache-0. Kubernetes needs a size for each claim, which Compose volumes don't have: it asks for 1Gi. | 1 GiB |
| Changes | Credentials | Credentials: These look like credentials, so they go in Secrets rather than the manifests: api's DATABASE_URL and JWT_SECRET, db's POSTGRES_PASSWORD and worker's DATABASE_URL. Saving the folder writes the Secrets to secrets.yaml, which .gitignore keeps out of git. | Move them into Secrets |
| Changes | Resources | CPU and memory limits: Compose limits api to 1.5 CPUs and 512 MiB. They become limits here too, and as no request is set, Kubernetes also reserves that much on a node: a pod waits until a node has it free. |  |
| Left out | Watch | Watch rules: api and worker have develop.watch rules. Kubernetes doesn't watch files: keep developing with the Compose app, and deploy again to update the cluster. |  |

## Files

| File | What it holds |
|---|---|
| `kustomization.yaml` | Lists the files below and puts their objects in the `shop` namespace |
| `namespace.yaml` | Namespace shop |
| `web.yaml` | ConfigMap web-nginx-conf, ConfigMap web-public, Service web, Deployment web |
| `api.yaml` | Service api, Deployment api |
| `worker.yaml` | Deployment worker |
| `db.yaml` | Service db, StatefulSet db |
| `cache.yaml` | Service cache, StatefulSet cache |
| `network-policies.yaml` | NetworkPolicy shop-frontend, NetworkPolicy shop-backend |
| `secrets.yaml` | Secret api-credentials, Secret worker-credentials, Secret db-credentials |
| `.gitignore` | Keeps `secrets.yaml` out of git |

`secrets.yaml` holds the app's Secrets, values and all, so `.gitignore` keeps it out of git. Make it on each machine that applies the folder, or keep the Secrets in a store of your own.

Rows marked Check are worth a look before you apply: they may not work as they do in Compose.
