# Local models

Backlog id `w3-local-models`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | `local-models` |
| Depends on | [w1-gpu](w1-gpu.md), [w0-http-proxy-ca](w0-http-proxy-ca.md), [w0-flags-policy](w0-flags-policy.md) |
| Touches | ai, compose-runner |

Why: Docker Model Runner, Podman AI Lab, Ollama, LM Studio and Foundry Local each keep their own models, and Model Runner's API is unauthenticated.
- Inventory from local servers on loopback, only while the Models page or AI setup is open: Ollama (`/api/tags`), Docker Model Runner, LM Studio (`/v1/models`), Foundry Local (through its CLI), Podman AI Lab and llama.cpp servers.
- Models page (`#/models`): each model with its provider, size, quantization, context length and a GPU fit lamp (memory needed against VRAM), plus its endpoint, with a warning when it listens beyond loopback without authentication. Actions: Test (one prompt, showing tokens per second), Use for Quayside AI, Pull (Ollama and Model Runner, with transfer progress) and Remove.
- Compose `models:` on any engine: the Compose runner provisions declared models through Model Runner when it's present, or Ollama in a container otherwise, injects the URL and model variables the Compose spec defines, and shows models as nodes in the app graph.
- Tests: provider fixtures, Compose model injection, flows, DOM. Docs: a new `local-models` page. Shots `models`, `app-graph-models`. CHANGELOG.
