# Compose to Kubernetes, with what changes spelled out

Backlog id `w2-compose-to-k8s`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [w2-kube-everywhere](w2-kube-everywhere.md) |
| Touches | kube, appmodel |

Why: Compose Bridge converts, but nothing explains what the conversion changes.
- A converter from the app model: Deployments (StatefulSets for services with volumes), Services for exposed ports, PersistentVolumeClaims, ConfigMaps (configs and env files), Secrets, init containers, sidecars from `network_mode: service:`, probes from health checks, resources from limits, replicas, and a Kustomize layout.
- A parity report: each Compose feature whose meaning changes (start order, bind mounts, builds that need a registry, Service types, aliases, restart policies, profiles, `extra_hosts`, devices and privileged mode), each with a lamp, an explanation and a choice.
- Preview for Kubernetes…, on an app: services beside their manifests, the parity report, Deploy to <context> (with a dry-run diff first) and Save as a Kustomize folder. Images for Quayside's own cluster are imported without a registry.
- Tests: golden manifests for `samples/`, live (deploy the shop sample to k3d), flows, DOM. Docs: a new `compose-to-kubernetes` page. Shots `compose-to-k8s-preview`. CHANGELOG.
