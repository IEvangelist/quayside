---
title: Extension API
description: Build an extension for Quayside in a folder, install it in dev mode and ship it as an image. Each one gets only the permissions you allow, checked on every call.
share: Quayside's own extensions, with a TypeScript SDK and a sample to start from
---

Quayside runs extensions built for it, beside [Docker Desktop's](/docs/extensions). An extension is a folder with a `quayside-extension.json` manifest and a web page. It can add pages to the sidebar, tabs to every container's, image's and app's page, commands to the [command palette](/docs/command-palette) and tools for agents. It gets only the permissions you allow when you install it, and Quayside checks each call its page makes against them.

Quayside extensions are in [Labs](/docs/labs). Turn on **Quayside extensions** in **Settings** > **Labs** to install one.

::shot extensions-quayside | Hello, installed from a folder in dev mode, and Log Lens, installed from an image, listed with three Docker Desktop extensions

## Install an extension

**Install from Folder…** on the **Extensions** page installs an extension you're building. **Install from an image** in **Extensions** > **Marketplace** takes an image, Quayside's or Docker Desktop's: an image of a Docker Desktop extension installs as one, through its own review. Before Quayside keeps anything, the review shows:

- where it comes from: the folder, or the image and its digest, with who signed the image, checked with cosign as [image updates](/docs/image-details#trust) are
- each permission in words, marked **New** when an update asks for one the installed copy wasn't given
- the containers its backend runs, if it has one
- the pages, tabs, commands and tools it adds, and how much of an agent's context its tools take

::shot extension-permissions | The review for Port Notes, an image its release workflow signed, with what it can do

**Cancel** has focus, and deletes what Quayside copied out of the image. **Install** keeps it and starts its backend. Installing a newer version of an extension replaces it, and asks again only for the permissions it doesn't have.

Each extension's card has **Open**, **Turn Off** and **Remove**. Turned off, its pages, tabs, commands and tools are gone, and its backend stops, until you turn it on again. **Remove** stops its backend, deletes its volumes and files and removes its image. An extension installed from a folder leaves the folder as it was.

## Dev mode

An extension installed from a folder is served from that folder while you work on it. Quayside reads `quayside-extension.json` again each time it changes, and every page and tab of the extension loads again when any of its files change. **Reload** on the extension's page does it at once.

A mistake in the manifest shows on the extension's page with where it is, such as `contributes.tools[0].effect`, and the extension keeps running as it was until the manifest is right again. A change that asks for a permission it wasn't given waits for **Review Update**, and the extension runs as it was until you allow it.

**Show Calls** on the extension's page lists the calls its page makes to Quayside as they happen, allowed or refused, with secrets masked. The [call log](/docs/diagnostics) has them too, under **Extensions**.

::shot extension-calls | Hello's page in Quayside, with its calls to Quayside listed under it

## The manifest

This is the manifest of [Hello](https://github.com/IEvangelist/quayside/tree/main/samples/extension-hello), the sample to start from:

```json
{
  "$schema": "https://ievangelist.github.io/quayside/schemas/quayside-extension.json",
  "manifestVersion": 1,
  "id": "hello",
  "name": "Hello",
  "version": "1.0.0",
  "publisher": "Quayside samples",
  "description": "Says hello to your running containers, and counts them for agents.",
  "icon": "icon.svg",
  "ui": { "entry": "index.html" },
  "permissions": ["containers:read", "notifications", "palette:commands", "mcp:tools", "network:fetch:api.github.com"],
  "contributes": {
    "pages": [{ "id": "home", "title": "Hello" }],
    "tabs": [{ "id": "greeting", "title": "Hello", "for": "container" }],
    "commands": [{ "id": "greet", "title": "Say Hello to Running Containers" }],
    "tools": [
      {
        "name": "count_containers",
        "title": "Count Containers",
        "description": "How many containers run on the engine in use, and how many are stopped.",
        "effect": "read"
      }
    ]
  }
}
```

| Key | Holds |
|---|---|
| `manifestVersion` | `1` |
| `id` | 2 to 30 lowercase letters, digits and single hyphens, starting with a letter. Its pages are served at `http://<id>.localhost` |
| `name`, `version`, `publisher` | What Quayside shows. `version` is a semantic version, such as `1.2.0` |
| `description`, `icon` | Optional. The icon is an SVG or PNG file in the folder |
| `ui.entry` | The page Quayside loads, such as `index.html` |
| `permissions` | What it may do, in the table below |
| `contributes` | The pages, tabs, commands and tools it adds |
| `backend` | Optional: `compose`, a Compose file in the folder, and `socket`, the socket its page calls |

Every file the manifest names must be in the folder, and no link may lead out of it. With `$schema` set, editors check the manifest against [its JSON schema](https://ievangelist.github.io/quayside/schemas/quayside-extension.json) as you type. Quayside checks it again each time it reads the folder, lists every problem at once, and refuses keys it doesn't know, since a misspelled key would otherwise do nothing.

### Permissions

| Permission | Lets the extension |
|---|---|
| `containers:read` | List containers and read their details, with environment values hidden |
| `containers:act` | Start, stop and restart containers |
| `images:read` | List images and read their details |
| `logs:read` | Read a container's logs, with secrets masked |
| `network:fetch:<hosts>` | Make HTTP requests to the hosts named, comma separated. `*.example.com` covers the names under `example.com` |
| `mcp:tools` | Give agents its tools |
| `palette:commands` | Add its commands to the command palette |
| `notifications` | Show notifications, which say which extension sent them |

Every extension may open Quayside's pages for a container, an image or an app (`navigate`), open http and https links in your browser (`openExternal`) and call its own backend.

Requests through `network:fetch` go out from Quayside with the proxy and certificates in [network settings](/docs/network-settings). Quayside follows a redirect only to a host the extension may reach, and refuses the request otherwise. A request can send 1 MB and receive 4 MB, and takes 30 seconds unless the call sets `timeoutMs`, up to 120.

### Contributions

| Key | Each entry | Adds |
|---|---|---|
| `pages` | `id`, `title`, and `path` for a page other than the entry | Up to 5 pages, each with an item under **Extensions** in the sidebar |
| `tabs` | `id`, `title`, `for` (`container`, `image` or `app`), and `path` | Up to 6 tabs, on every page of that kind |
| `commands` | `id`, `title` | Up to 10 commands in the command palette, with `palette:commands` |
| `tools` | `name`, `title`, `description`, `effect` (`read`, `change` or `destroy`), and `input`, a JSON schema for its arguments | Up to 10 tools for agents, with `mcp:tools` |

A page or tab without a `path` loads the entry page, which reads where it shows from `quayside.context`.

## The SDK

Quayside puts `window.quayside` on every page it serves, before the page's own scripts run, so a plain script needs nothing installed. [`@quayside/extension-sdk`](https://www.npmjs.com/package/@quayside/extension-sdk) adds TypeScript types for it, a client that says so when the page runs outside Quayside, and a mock for tests and previews.

```sh
npm install @quayside/extension-sdk
```

```ts
import { createClient, isQuaysideError } from "@quayside/extension-sdk";

const quayside = createClient();
await quayside.ready();
try {
  const running = await quayside.containers.list({ all: false });
  await quayside.notify({ title: `${running.length} running`, tone: "ok" });
} catch (e) {
  if (isQuaysideError(e) && e.code === "permission") console.warn(e.message);
}
```

| Call | Needs | Answers with |
|---|---|---|
| `containers.list({ all })` | `containers:read` | The containers on the engine in use; running ones only with `all: false` |
| `containers.inspect(id)` | `containers:read` | The engine's details for one container, with environment values hidden |
| `containers.start(id)`, `stop(id)`, `restart(id)` | `containers:act` | `{ ok: true }` once the engine has done it |
| `images.list()`, `images.inspect(ref)` | `images:read` | The images, or one image's details |
| `logs.read(id, { tail })` | `logs:read` | The last `tail` lines (100 unless set, at most 1,000), each with its time and stream |
| `net.fetch(url, init)` | `network:fetch` for its host | The status, headers and body, in base64 when it isn't text |
| `notify(notice)` | `notifications` | The notice as shown |
| `navigate(target)` | Nothing | Opens `containers`, `images`, `apps`, a `container` (and one of its tabs), an `image`, an `app` or one of the extension's own pages |
| `openExternal(url)` | Nothing | Opens an http or https link in your browser |
| `backend.request(request)` | Nothing | Its backend's answer |

A call Quayside refuses rejects with a `QuaysideError` whose `code` says why: `permission` when the extension wasn't given what the call needs, `origin` when the call came from a page that isn't the extension's, `disabled` or `off` when the extension or Quayside extensions are turned off, `busy` when the page calls faster than 30 times a second, `invalid` for arguments Quayside can't use, and `failed` when the engine or the network says no. Its `message` says what happened in words a person can read.

`createMockClient({ permissions, containers, logs, fetch })` answers from what you give it and refuses calls the permissions you list don't allow, so tests see the same `permission` errors the extension will.

### Tools for agents

```ts
quayside.tools.handle("count_containers", async (args, { client }) => {
  const all = await quayside.containers.list();
  return { running: all.filter((c) => c.state === "running").length, total: all.length };
});
```

Agents connected to [Quayside's MCP server](/docs/mcp-server) find an extension's tools in a toolset named after its id, which `load_toolset` lists while the extension is installed and turned on. Each tool is named `ext_<id>_<name>`. A call runs in the extension's page, which Quayside loads out of sight for it and unloads two minutes after its last call. A tool whose `effect` is `change` or `destroy` asks you first, as Quayside's own tools do, and **Allow for this session** covers that extension's tools alone. Quayside checks the arguments against the tool's `input` schema before the page sees them, and refuses an install whose tools would take more than 10,000 bytes of an agent's context, saying by how much.

### Palette commands

```ts
quayside.commands.handle("greet", async () => {
  const running = await quayside.containers.list({ all: false });
  await quayside.notify(`Hello to ${running.length} running containers`);
});
```

A command shows in the palette under **Extensions**, with the extension's name beside it, and runs in the extension's page as a tool does.

### The page's context and theme

`quayside.context` says where the page is showing: `{ kind: "page", page }`, a `tab` with the container's `id` and `name`, the image's `ref` or the app's `name`, or `service` while it runs a tool or a command. `quayside.onContext` calls back when it changes, as when a tab moves to another container.

The page gets Quayside's colors as CSS variables, in the theme in use and again whenever it changes: `--quayside-bg`, `--quayside-surface`, `--quayside-surface-alt`, `--quayside-ink`, `--quayside-ink-2`, `--quayside-ink-3`, `--quayside-line`, `--quayside-line-strong`, `--quayside-accent`, `--quayside-accent-ink`, `--quayside-ok`, `--quayside-warn`, `--quayside-danger`, `--quayside-info`, `--quayside-focus`, `--quayside-font` and `--quayside-mono`. `quayside.theme` has the same values and whether the theme is light or dark.

## Ship it as an image

An image labeled `dev.quayside.extension` is a Quayside extension. The label names the folder in the image that holds `quayside-extension.json`:

```dockerfile
FROM scratch
LABEL dev.quayside.extension="/extension"
COPY quayside-extension.json index.html main.js style.css icon.svg /extension/
```

Quayside pulls the image, copies that folder out of a container it creates and never starts, and checks who signed the image before the review. An image built on this computer that was never pushed installs as it is, and the review says nothing checked its signature.

When your organization's policy names the [registries Quayside may use](/docs/managed-settings#allowed-registries) or [requires signed images](/docs/managed-settings#signed-images), an extension's image is held to it as a container's image is. One from another registry, or one cosign can't verify, doesn't install, and the reason names the policy's key.

## Backends

A backend is a Compose file in the extension's folder, run with Docker Compose through [Quayside's Docker API](/docs/docker-api) as a Docker Desktop extension's is, in a Compose project named `quayside-qx-` and the extension's id. The review lists its images, and anything that reaches past its own containers, such as the Docker socket, privileged containers or published ports. A Compose file that reads files on this PC is refused. With `socket` set, the page reaches the backend with `backend.request`, through the socket it listens on under `/run/guest-services`.

## Keeping extensions apart

Each extension's pages come from `http://<id>.localhost` on a port Quayside picks, so extensions can't read each other's storage or Quayside's. The server answers on 127.0.0.1 and [::1] only, and serves each extension only its own folder, with a Content Security Policy that lets a page load its own files and connect only to its own address. Everything else goes through `window.quayside`.

Each call goes from the page to Quayside's window, which hands it to the backend with the address it came from. The backend checks that the address is the extension's own, that the extension is installed and turned on, and that it was given the permission the call needs, then runs it and records it in the call log. A page that calls faster than 30 times a second is told to wait.

## Command line

`quayside extensions` lists Quayside extensions, installs one from a folder or an image after showing what it asks for, and turns them on, off or removes them. [Command line](/docs/command-line#extensions) has the details.

## Turn it off

Turning **Quayside extensions** off in **Settings** > **Labs** stops them all: their pages, tabs, commands and tools go, calls from their pages are refused, and agents can't load their toolsets. What's installed stays, and comes back when you turn them on again.
