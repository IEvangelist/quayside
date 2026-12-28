# dotnet-solution for Kubernetes

Quayside made these manifests from compose.yaml. Apply them from this folder with `kubectl apply -k .`, or deploy the app from Quayside, which shows what changes in the cluster before it changes anything.

## What changes

| Lamp | Feature | What happens | Choice |
|---|---|---|---|
| Check | Images built here | Images built on this PC: web is built from source here, as dotnet-solution-web. A cluster pulls its images, so they have to reach it. The manifests name them as they are, so the cluster has to find them in a registry it already reaches. | Use the names as they are |
| Changes | Published ports | Published ports: In Compose, web publishes 8080 on this PC. In the cluster, each is reachable by name at its container's port: web:8080. Nothing is published outside the cluster. Forward a port from the app's page in Quayside, or with kubectl port-forward, to reach one from this PC. | Inside the cluster only |
| Left out | Watch | Watch rules: web has develop.watch rules. Kubernetes doesn't watch files: keep developing with the Compose app, and deploy again to update the cluster. |  |

## Files

| File | What it holds |
|---|---|
| `kustomization.yaml` | Lists the files below and puts their objects in the `dotnet-solution` namespace |
| `namespace.yaml` | Namespace dotnet-solution |
| `web.yaml` | Service web, Deployment web |

Rows marked Check are worth a look before you apply: they may not work as they do in Compose.
