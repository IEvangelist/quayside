---
title: Local models
description: See the model servers on this computer and their models, which fit your GPU, test one, pull new ones, use one for Quayside's AI, and give apps the models their compose files declare.
share: Every local model on this computer, on one page
---

Ollama, Docker Model Runner, LM Studio, Foundry Local, Podman AI Lab and llama.cpp's server each keep their own models, in their own folders, behind their own APIs. The **Models** page lists every one of them that answers on this computer, with the models each keeps and whether each fits your GPU. From there you can test a model, pull a new one, remove one, and point Quayside's [AI](/docs/ai) at one. Apps whose compose files declare models get them on any engine.

It's a [Labs](/docs/labs) feature with the id `local-models`. Turn it on in **Settings** > **Labs**, and **Models** joins the sidebar under Templates.

::shot models | The Models page with Ollama's four models and LM Studio's two, each with its size, context and whether it fits the GPU

## Servers and addresses

Quayside asks each server at the address it listens on by default, on this computer only:

| Server | Where | What Quayside reads |
|---|---|---|
| Ollama | `127.0.0.1:11434`, or the port `OLLAMA_HOST` names | Its models, the ones in memory, and each model's details once |
| Docker Model Runner | `127.0.0.1:12434` | Its models and their sizes |
| LM Studio | `127.0.0.1:1234` | Its downloaded models, and which are loaded |
| Foundry Local | The port its `foundry` command reports | Its downloaded models, and which are loaded |
| Podman AI Lab | `127.0.0.1:10434` | Its models, and the ones in memory |
| llama.cpp server | `127.0.0.1:8080` | The model it serves. Something else answering on 8080 doesn't count |

Each address is tried on `127.0.0.1` and `::1`, and nothing else: Quayside never asks a server on another computer. It asks only while the Models page or AI setup is open, every 30 seconds while the window shows and never while it's hidden. With no server running, the check takes under a second. **Refresh** at the top of the Models page (<kbd>F5</kbd>), or **Check Again** when it found none, asks right away.

Servers that don't answer fold into **Not running** at the bottom of the page, each with where Quayside looked. Foundry Local picks a new port each time it starts, so Quayside asks its `foundry` command where it is; without the command, the row says so.

## Each model

A server's section shows its lamp, version, address and the program that holds its port, then its OpenAI-style API address with a copy button. Apps and other tools send OpenAI requests there.

Each model's row shows its name as requests use it, its parameters, family and quantization, its size, the longest context it takes in tokens, and the **GPU** lamp:

| Lamp | Means |
|---|---|
| Fits the GPU | All of it fits in the GPU's memory |
| 60% on the GPU | Part of it fits, and the rest runs on the CPU, more slowly |
| Runs on the CPU | It doesn't fit, or this computer has no GPU with memory of its own |
| Size unknown | The server doesn't say how big it is |

The thin meter under the lamp is how much of the GPU's memory the model needs, and the line under it gives the numbers. When a model needs more than the GPU has, the meter fills to the share the GPU holds and hatches the rest, the part that runs on the CPU. For a model the server hasn't loaded, that's an estimate: the model's weights, the cache for a 4,096-token context (or the model's own limit when it's smaller) and working buffers. Hover over the lamp to see what the estimate counts. A loaded model shows what the server reports instead, such as **Uses 3.3 GB of 12.9 GB**, and **In memory** says until when it stays loaded.

Quayside counts the GPU with the most memory of its own. On a Mac the GPU shares the system's memory, so Quayside counts three quarters of it. Integrated GPUs on Windows and Linux don't count, since these servers run models on the CPU beside them.

## Test a model

**Test** sends one prompt, "In one short sentence, what does a container image hold?", with room for 64 tokens in the answer, and nothing else. The reply appears as it streams, then how long it took and how fast it came: tokens a second, how long until the first token, and how long the server took to load the model when it wasn't in memory. **Stop** ends a test, and **Test Again** sends the prompt again.

Embedding models turn text into vectors for search and don't answer prompts, so they have no **Test**.

## Use a model for Quayside's AI

**Use for Quayside AI…**, in a model's menu or after a test, shows what changes in AI setup before anything does: the provider, the address and the model, now and after. **Use This Model** saves them, so Diagnose, Explain, the other assists and [Ask Quayside](/docs/ai#ask-quayside) send their questions to that model, on this computer. The row then carries a **Quayside AI** tag.

The assistant works through Quayside's tools, so the dialog warns when a server says a model wasn't trained to call tools. An organization's [managed settings](/docs/managed-settings) can keep local models out of Quayside's AI, and the dialog says so.

With **Local Model** chosen in AI setup, **Found on this PC** lists the chat models these servers keep, and choosing one fills in the server, address and model the same way.

## Pull a model

**Pull a Model…** pulls into Ollama or Docker Model Runner. Type a name, such as `qwen3:0.6b` for Ollama or `ai/smollm2` for Model Runner, or pick one of the small ones the dialog suggests. Quayside checks the name before sending it, and says when the server has it already.

The server downloads the model itself: Ollama from its library at ollama.com, Model Runner from Docker Hub, or Hugging Face for an `hf.co` name. The pull runs in [Activity](/docs/activity), with a bar for each layer and **Cancel**, and the same bars show under the server while it runs. LM Studio, Foundry Local and Podman AI Lab get models through their own apps.

## Remove a model

**Remove…** in a model's menu asks first, naming the model and its size, then Ollama or Model Runner deletes it. Apps that use it fail until it's pulled again. Other servers remove their models in their own apps, and the menu says where.

## A server open to your network

A server that listens beyond this computer, such as on `0.0.0.0`, and answers without a key lets any device on your network use its models. Its lamp reads **Open to your network**, and a warning says where it listens and how to bind it to `127.0.0.1`. Quayside never changes a server's settings itself.

| Server | Bind it to this computer |
|---|---|
| Ollama | Set `OLLAMA_HOST` to `127.0.0.1` for the Ollama server (`setx OLLAMA_HOST 127.0.0.1:11434` on Windows), then quit Ollama and start it again |
| Docker Model Runner | `docker model reinstall-runner --host 127.0.0.1`. On Docker Desktop, turn host-side TCP support off and on again in its AI settings |
| LM Studio | Turn off **Serve on Local Network** in its Developer tab, or turn on **Require Authentication** |
| llama.cpp server | Start `llama-server` with `--host 127.0.0.1`, its default, or give it a key with `--api-key` |

## Models in compose files

A compose file can declare the models its services use, with the top-level `models:` element from the Compose specification. Quayside provides them when the app starts, on every engine, and hands each service the address and name to use:

```yaml
services:
  api:
    build: ./api
    models:
      chat:
        endpoint_var: CHAT_URL
        model_var: CHAT_MODEL
      embeddings:
        endpoint_var: EMBED_URL
        model_var: EMBED_MODEL

models:
  chat:
    model: ai/qwen3:0.6B-Q4_K_M
    context_size: 8192
  embeddings:
    model: ai/all-minilm
```

A service that lists a model by its key alone, as `models: [chat]`, gets `CHAT_URL` and `CHAT_MODEL`: the key in capitals, with hyphens as underscores. The URL is the model's OpenAI-style API, ending in `/v1/`.

Who serves the models depends on the engine:

| Engine | Quayside |
|---|---|
| Docker Engine with Docker Model Runner running | Uses Model Runner, as `docker compose` does: pulls each model it doesn't have, and sets `context_size` and `runtime_flags` with `docker model configure` |
| Every other engine, and Docker without Model Runner | Adds an `ollama` service to the app, running `ollama/ollama:0.40.26`, on the networks of the services that use models. It keeps models in the `quayside-ollama` volume, so each model downloads once for every app, and gets every GPU when the engine gives containers CUDA |

Before a service that uses a model starts, Quayside pulls the models the provider doesn't have yet, and the app's progress shows each one. Ollama names some models differently: `ai/qwen3:0.6B-Q4_K_M` runs as `qwen3:0.6b`, and the app's checks say so. For a model with no counterpart in Ollama's library, add `x-ollama-model` with the name Ollama uses:

```yaml
models:
  coder:
    model: myorg/coder:v2
    x-ollama-model: qwen2.5-coder:1.5b
```

Ollama gives every model the largest `context_size` the file sets, and doesn't take Model Runner's `runtime_flags`, so the checks list those too. Taking the app down, even with its volumes, leaves `quayside-ollama` and its models for the next app.

With Local models off, the app starts without its models: its [checks](/docs/app-details#checks) list that as a problem, and **Start Anyway** goes ahead.

The app's graph shows each model as a node its services wait on, with who serves it, and the **Services** tab lists them under the services.

::shot app-graph-models | The notes app's graph: the ollama service Quayside added serves the chat and embeddings models, which feed api

## From a terminal

`quayside models` lists the models on the servers that answer, with each one's size, context, GPU lamp and whether it's loaded, and warns about a server open to your network. `--all` adds the servers that aren't running and where Quayside looked, and `--json` prints everything for scripts. While Local models is off, it exits with code 6 and says how to turn it on. See [Command line](/docs/command-line).

## Agents

The `models` toolset of the [MCP server](/docs/mcp-server) has `list_models`, for an agent wiring an app to a local model, and `pull_model`, which asks you first. Removing a model, testing one and choosing the one Quayside's AI uses stay with you.
