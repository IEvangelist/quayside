# python-worker for Kubernetes

Quayside made these manifests from compose.yaml. Apply them from this folder with `kubectl apply -k .`, or deploy the app from Quayside, which shows what changes in the cluster before it changes anything.

## What changes

| Lamp | Feature | What happens | Choice |
|---|---|---|---|
| Check | Images built here | Images built on this PC: app is built from source here, as python-worker-app. A cluster pulls its images, so they have to reach it. The manifests name them as they are, so the cluster has to find them in a registry it already reaches. | Use the names as they are |
| Left out | Watch | Watch rules: app has develop.watch rules. Kubernetes doesn't watch files: keep developing with the Compose app, and deploy again to update the cluster. |  |

## Files

| File | What it holds |
|---|---|
| `kustomization.yaml` | Lists the files below and puts their objects in the `python-worker` namespace |
| `namespace.yaml` | Namespace python-worker |
| `app.yaml` | Deployment app |

Rows marked Check are worth a look before you apply: they may not work as they do in Compose.
