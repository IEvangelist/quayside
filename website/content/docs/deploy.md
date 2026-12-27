---
title: Deploy
description: Publish an Aspire AppHost to a Compose file, run exactly what will ship on your own engine, then deploy it with aspire deploy.
share: Run your Aspire app here before it ships
---

The Deploy page takes an app from an Aspire AppHost to a deployment. Aspire describes your whole app in code and deploys it to Docker Compose, Kubernetes or Azure. Quayside publishes your AppHost, opens the Compose file Aspire writes as an app so you can run it on your engine first, and then hands off to `aspire deploy`. Open it from **Deploy** in the sidebar, from **Publish from Aspire…** on the [Apps](/docs/apps) page, or with **Deploy with Aspire** in the command palette.

::shot deploy | The Deploy page's steps, from the Aspire CLI to publishing, beside the list of deployment targets

The steps sit on a numbered rail under **Ship an app**. A step shows a check when it's done and turns amber when it needs your attention. Quayside remembers your AppHost and its last publish between visits. **How Deployment Works** in the header opens Aspire's deployment docs.

::diagram aspire-deploy | Run what will ship on your own engine, then deploy from the same AppHost

## Get the Aspire CLI

Quayside looks for `aspire` on your `PATH` and in `%USERPROFILE%\.aspire\bin`. When it finds the CLI, the step shows its version and a button to check again. Otherwise it shows install commands for PowerShell and WinGet, each with a copy button:

```powershell
irm https://aspire.dev/install.ps1 | iex
```

```powershell
winget install Microsoft.Aspire
```

Run either one, then select **Check Again**. **Other ways to install** opens Aspire's install guide.

## Choose your AppHost

Select **Choose Folder…** and pick the folder that holds your AppHost: `apphost.cs`, `apphost.mts`, `apphost.go` or an AppHost project. Aspire looks inside the folder for it. Once you've chosen, the step shows the path, and **Change…** picks another. **New to Aspire? Start here** opens Aspire's first-deployment guide.

## Add a Docker Compose environment

`aspire publish` only writes a Compose file when your AppHost has a Docker Compose environment. Add the integration from your AppHost folder:

```powershell
aspire add docker
```

Then add one line to your AppHost. Pick **C#**, **TypeScript** or **Go** to see it in your language:

| Language | Line to add |
|---|---|
| C# | `builder.AddDockerComposeEnvironment("compose");` |
| TypeScript | `builder.addDockerComposeEnvironment("compose");` |
| Go | `builder.AddDockerComposeEnvironment("compose")` |

If a publish finishes without a Compose file, this step turns amber and asks you to add the integration and publish again.

## Publish and run it here

**Publish** runs `aspire publish` for your AppHost and writes the output to an `aspire-output` folder inside it. Publishing builds and starts the AppHost once, so it takes a while. The job appears in [Activity](/docs/activity) as "Publish" plus the folder name, and the step shows the last few lines of Aspire's output with a **Cancel** button. If the publish fails, the step shows the line from Aspire that explains why and offers **Try Again**.

When it succeeds, the step says when you published and where. Quayside looks for the Compose file at the top of `aspire-output` or one folder down. **Run in Apps** opens it as an app named after your AppHost folder, tagged Aspire in the Apps list, so you can start it there and check what will ship. Fill in any parameters in its `.env` file first. **Publish Again** publishes after you change the AppHost, and **Show Files** shows the Compose file in File Explorer.

## Deploy it

From your AppHost folder, run:

```powershell
aspire deploy
```

It deploys to every target your AppHost declares. **aspire deploy reference** opens the command's docs.

> [!NOTE]
> `aspire deploy` to Docker Compose needs Docker or Podman and doesn't support WSL Containers. Quayside's Apps page runs the published Compose file on any engine, WSL Containers included.

## Deployment targets

Beside the steps, or below them in a narrow window, the page links to Aspire's docs for each target:

| Target | Runs on |
|---|---|
| Docker Compose | Any machine with Docker or Podman |
| Kubernetes | The cluster your `kubectl` context points at |
| Azure Container Apps | Serverless containers that Aspire provisions for you |
| Azure Kubernetes Service | A managed cluster, set up end to end |
| Azure App Service | Web apps with slots and CI/CD |

## Cloud networks

Below the steps, **Cloud networks** connects a container network to a private network in Azure, AWS, Google Cloud or your own data center over IPsec or WireGuard, so containers can reach private databases and endpoints while you develop. See [Cloud networks](/docs/cloud-networks) for setup guides.
