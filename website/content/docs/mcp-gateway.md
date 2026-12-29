---
title: MCP gateway
description: Run MCP servers from the MCP Registry in sandboxes of their own, and let your agent use their tools through Quayside, each tool off, asking you first or allowed.
share: Other publishers' MCP servers, each in a sandbox, asking you first
---

An MCP server gives your agent tools: GitHub's opens issues and reads code, Playwright's drives a browser. Added straight to an agent, each one runs with everything your account can reach: your files, your network, and every secret in its configuration. With the MCP gateway, Quayside runs each server in a [sandbox](/docs/sandboxes) of its own that reaches only the hosts its entry names, and your agent reaches every server through Quayside's one connection. Each tool is **Off**, **Ask First** or **Allow**, and every call goes in the call log.

It's a [Labs](/docs/labs) feature with the id `mcp-gateway`. Turn it on in **Settings** > **Labs**, and **MCP servers** appears in the Agents section of the **AI** page.

::shot mcp-gateway | MCP servers on the AI page: GitHub running in its sandbox, Playwright stopped, Brave Search waiting for its key and Notion waiting for a sign-in

## Add a server

**Add Server…** in **AI** > **MCP servers** opens the [MCP Registry](https://registry.modelcontextprotocol.io), the official list of MCP servers. It starts with a short list of recommended servers; type to search the rest. Each server shows who published it, its version, a line about what it does, and the ways it runs: an npm or PyPI package, an image, or a remote server. The registry checks that a publisher owns the name it publishes under, so `io.github.github/github-mcp-server` comes from the GitHub account `github`, and a name such as `com.notion/mcp` from the owner of `notion.com`.

Choosing a server opens its review, and nothing is saved until you add it:

| On the review | |
|---|---|
| How it runs | Its package or image in a sandbox on this computer, or its remote endpoint. Ways Quayside can't run are left out, and when none is left the review says why |
| Toolset name | What agents load it by. Its tools become `<name>.<tool>`, such as `github.create_issue`. It can't be a name one of Quayside's toolsets or an installed [Quayside extension](/docs/extension-api) already has |
| Settings | The values and secrets its entry asks for. Secrets go to the credential store, under this server's name |
| Hosts it can reach | The hosts from its entry: where its package comes from, and the services it works with. Add or remove hosts here |
| What adding it does | The sandbox, its kernel, its network, when it starts, and that every tool starts at **Ask First** |

Adding a server makes its sandbox and saves its secrets. It starts the first time an agent calls one of its tools.

::shot mcp-gateway-review | The review before adding GitHub, with how it runs, its token, the hosts it can reach and what adding it does

## Sandboxes and remote servers

A server on this computer runs in a sandbox on the engine you use. An npm package runs with `npx` in Node's image, a PyPI package with `uvx` in uv's image, and an image package as its own image, with the entrypoint its publisher gave it. The server is the sandbox's first process, and Quayside talks to it over its standard input and output, so it opens no ports.

| The sandbox | |
|---|---|
| Kernel | Its own, through gVisor or Kata Containers, when the engine has a runtime whose check passes. Otherwise the engine's own kernel, and the review and the server's page say why, as on WSL Containers |
| Network | Only the hosts on its list, on ports 80 and 443, through the sandbox's egress gateway. A host it asks for and doesn't have shows as a request you can allow, as for any [sandbox](/docs/sandboxes#hosts-a-sandbox-asks-for) |
| Folders | None, unless its entry asks for one. Then only the folder you choose, at `/mcp/folders/...` in the sandbox |
| Secrets | Environment variables from the credential store, kept under this server's name. No other server or sandbox gets them |

The servers' sandboxes show on the **Sandboxes** page with an **MCP server** chip and **Open MCP Server**. The gateway starts and stops them, so start, stop and remove a server from its own page.

A remote server runs elsewhere. Quayside connects to it over MCP's Streamable HTTP, sends only the headers you set or your sign-in, and never follows a redirect, so neither reaches a host the entry didn't name. The arguments of each call you allow leave this computer, and the approval says so.

Quayside can't run a few kinds of server yet, and the review names the reason: NuGet packages and MCP bundles (`.mcpb`), remote servers on MCP's older SSE transport or on plain HTTP, and servers that take a secret in their URL or as a command-line argument, where other programs could read it. Apple's containers take environment values only as command-line arguments too, so on Apple containers a server that needs a secret can't be added. Windows containers run Windows images only, so a server on this computer needs one of the Linux engines.

## Connect your agent

Agents reach the gateway's servers with `--gateway` after `mcp`. While the gateway is on, **Add to VS Code**, **Add to Copilot CLI** and **Add to Claude Desktop** in the Agents section add it, and an agent you added before shows **Update**. By hand, the arguments are:

```json
"args": ["mcp", "--gateway"]
```

Each server you turned on appears in `load_toolset`'s list by its toolset name, with how many tools it offers. Its tools stay out of the agent's list until the agent loads that toolset, since another publisher's tools can be many and long. Loading one reads the tools Quayside kept from the server's last start, or starts the server to read them the first time. The server's page says how many kilobytes its tools add to an agent's context, and the toolset loads with them.

An agent connected without `--gateway` gets Quayside's own tools and none of the gateway's.

## Each tool's level

Every tool has a level, and every tool starts at **Ask First**:

| Level | An agent's call |
|---|---|
| Off | Refused without asking, and never sent to the server. The tool leaves the agent's list |
| Ask First | Quayside asks you first, with the server, its publisher and the arguments it would be sent, secrets masked. **Allow for This Session** covers that tool on that server until the agent disconnects |
| Allow | Runs without asking |

What a server says about its own tools, such as a tool that only reads, shows on its page as a hint and never changes the level: Quayside can't check another publisher's description. An unanswered question is refused after 2 minutes, as for Quayside's [own tools](/docs/mcp-server#changes-ask-you-first).

::shot mcp-gateway-approval | Visual Studio Code asks to run create_issue on GitHub, with the arguments it would send

## A server's page

Choose a server's name in **MCP servers** to open its page:

| Tab | |
|---|---|
| Tools | Each tool as agents see it, what it does, its calls, failures and average time, and its level. **Set Every Tool…** sets them all at once, and a filter finds one in a long list |
| Flight Recorder | When it started and stopped, and each call: which agent made it, whether it ran and how you allowed it. A sandboxed server's record also has the requests through its egress gateway, read after each call and when it stops |
| Settings | Its toolset name, how long it may sit idle, its settings, its secrets and the hosts its sandbox can reach. A secret shows only whether it's saved. A change to what it runs with or what it can reach stops it, and it starts with the change on its next call |

The facts above the tabs say how many tools it offers, how big its tool list is, its calls, what it runs, its kernel and how long its last start took.

::shot mcp-server-tools | GitHub's page with each tool's level, calls and what it does

## Starting and stopping

A server starts on its first call, or with **Start** on its page or the play button in its row. The first start pulls its image and, for a package, downloads it, which can take a few minutes; later starts take seconds. A server stops after 10 minutes without a call, or the time set on its page, from 1 minute to a day, and when Quayside quits. Turned off, a server leaves every agent's list and nothing starts it.

| Lamp | Means |
|---|---|
| Running | It's started and answers calls |
| Starting | Its image, package or handshake is on the way |
| Stopped | It starts on the next call. A remote server reads **Not Connected** |
| Needs a Secret | A setting it needs has no value yet. A call says which |
| Needs Sign In | A remote server asked for a sign-in |
| Didn't Start | Its last start failed. Its row and page show what it said |
| Off | You turned it off |

## Signing in to a remote server

Some remote servers, such as Notion's, sign you in rather than taking a key. **Sign In** finds where the server signs people in from what it answers without a token, registers Quayside there, and opens the sign-in page in your browser. The answer comes back to a listener on `127.0.0.1` that Quayside opens for that sign-in only, with PKCE so nothing else can use it. The tokens go to the credential store under the server's name, and Quayside renews them before they expire. **Sign Out** in the server's menu forgets them.

## Calls and records

Every call is in the [call log](/docs/diagnostics#call-log) as `MCP · <server>.<tool>`, with the agent, its arguments and how you allowed it. Secrets are masked there, including the server's own when an agent or a result repeats one, and a result that holds one of the server's secrets reaches the agent masked. [OpenTelemetry](/docs/opentelemetry) gets each call as a span with `gen_ai.tool.name` set to the tool and `quayside.mcp.server` to the server.

Agents can look too: the `gateway` toolset has `list_mcp_servers`, with each server's state and tools, and `search_mcp_registry`, to suggest a server. Only you add one.

## Performance

The gateway adds about 5 ms to a call, in Quayside's tests and with a server in a sandbox on WSL Containers, against a budget of 20 ms. Nothing polls: the AI page and a server's page update when something changes, a server's flight recorder reads what it reached only after it's used, and a server that sits idle stops. Three idle servers take less than a tenth of a percent of one core. [Performance](https://github.com/IEvangelist/quayside/blob/main/docs/performance.md) has the numbers.
