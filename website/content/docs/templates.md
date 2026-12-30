---
title: Templates
description: Launch a database, message broker, cloud emulator or dashboard from a pinned image, with free ports, passwords in the credential store and a connection string to copy.
share: A database and its connection string in one step
---

Templates start the services an app talks to while you build it: databases, message brokers, cloud emulators, a mail catcher, and dashboards for logs and traces. Each one runs an image pinned to the digest Quayside was tested with. Open them from **Templates** in the sidebar, or type "Launch" and a template's name in the [command palette](/docs/command-palette).

::shot templates | The Templates page with PostgreSQL, the Aspire dashboard and Kafka with a UI launched, and the Databases section below

Each row says which processors its images run on and whether it runs on the active engine. A template that can't run here says why, and its **Launch…** stays off. The size is what it downloads on this computer. Nothing downloads until you launch one.

## Find a template

Beside the filter box, **All**, **Containers** and **Apps** pick a kind of template. An app is a template that's a Compose file: its row has an App tag, and it launches on the [Apps](/docs/apps) page. The **All Categories** menu narrows the list to one category. **Filters** narrows it to templates that run on this computer, have a web page, need no sign-in, have no license to accept or that you've launched on the active engine, and you can tick any number of them. Each choice in these menus says how many templates it would show with the other filters as they are, so one that would show none says 0.

::shot templates-filters | The Filters menu open with Has a Web Page and No License to Accept ticked, and their chips under the toolbar

Each filter that's on shows as a chip under the toolbar. A chip's remove button turns its filter off, and **Clear Filters** turns them all off. When some templates can't run on this computer, such as SQL Server on a PC with an Arm processor, **Runs on This Computer** starts on. Remove its chip to see those templates and the reason each one can't run.

**By Category**, at the right of the toolbar, lists the templates in sections. **By Name** and **By Download Size**, smallest first, put them in one list, with each template's category before its summary.

::shot templates-filters-size | Templates that need no sign-in, by download size, in one list

The filters and the sort are part of the page's address, so **Back** returns to the page as you left it. When the text and the filters match nothing, the page says which filters are on, and its **Clear Filters** clears the text too.

## Launch a template

**Launch…** opens a dialog with what Quayside is about to do. It suggests a **Name** nothing else uses, such as `postgres` and then `postgres-2`, for the container, or for the app and its containers when the template is a Compose file. **Ports** start as the template's usual ports when they're free on this computer; when one is in use, Quayside picks the next free port and says which one was taken. You can type others from 1024 up, or clear one for Quayside to pick.

With **Keep data in a volume** on, the data lives in a volume named after the launch, such as `postgres-data`, which stays when the container is removed. **Credentials** lists the user names and databases the template sets. Quayside makes new passwords for each launch and keeps them in Windows Credential Manager, the Keychain on a Mac or the Secret Service keyring on Linux.

**Reachable from other devices** is off, so ports open on 127.0.0.1 and only this computer can connect. Turned on, they open on every network interface, and the dialog warns when the template has no password to keep other devices out.

**Launch** then downloads the images, creates the volumes, starts the container or app, and waits until its health check passes or it answers on its port. Each step shows how long it took, and a download shows each layer as it arrives.

::shot template-launch | Launching PostgreSQL, with a bar for each layer of its image

The launch is a job in [Activity](/docs/activity), so **Run in Background** closes the dialog and the launch carries on. Until it finishes, the **Launched** list shows it with **Show Progress**. **Cancel**, or a launch that fails, removes the container, app, volumes and passwords it made and keeps the images it downloaded. A container that stops or reports unhealthy while Quayside waits for it fails the launch, and the dialog shows its last log lines. One that hasn't said it's ready in time counts as launched, with a warning to read its logs. Most templates get three minutes; the slower ones, such as SQL Server and the emulators, get up to seven.

## Newer versions

**Check for Newer Versions**, at the top of the page, asks each template's registry for a newer tag of the same kind as the one Quayside tested: `18.7-alpine` can move to `18.8-alpine` or `19.0-alpine`, never to `19.0` or `18.8-bookworm`. A template with one shows it on its row, such as "19.0-alpine available". When [automatic update checks](/docs/images#check-for-updates) are on under **Settings** > **Images**, the page checks as it opens. Quayside keeps the answer for six hours, so opening the page again doesn't ask the registries; the button asks again. Templates that are Compose files aren't checked.

The Launch dialog of such a template has a **Version** choice: the tested tag, picked to start with, or the newer one. A newer tag runs by its name, without the digest Quayside pinned, and its download size isn't known beforehand. When the newer tag starts with a different number, such as PostgreSQL 19 after 18, the dialog warns that a new major version can change the ports, settings or data the template expects.

## Licenses and tokens

SQL Server and the Service Bus and Event Hubs emulators ask you to accept a license. Their dialog links to it, and **Launch** stays off until you tick **I accept**. Quayside sets the image's acceptance, such as `ACCEPT_EULA=Y`, only after you tick it, and remembers that you accepted it for the next launch.

::shot template-license | SQL Server's Launch dialog, with Launch off until its license is accepted

LocalStack needs the auth token from your LocalStack account. Paste it into the dialog, which links to where you get one. Quayside keeps it in the credential store with the template's passwords.

## Connect

When a launch is ready, the dialog shows how to connect: each connection string the template knows, such as a URL, a .NET connection string and JDBC, with passwords shown as dots. **Copy** copies a string with its password, and **Show Passwords** shows them. A template with a web page, such as pgAdmin, RabbitMQ's management UI or Grafana, has **Open in Browser**, which signs you in to the Aspire dashboard with its token.

The **Launched** list at the top of the page keeps each launch on the active engine, with a lamp that follows its containers and says Removed when something deleted them outside Quayside. **Connect** opens the same panel, and the menu opens the container or the app.

::shot template-connection | The connection panel for postgres, with its password masked

A second launch of the same template is separate from the first. Another PostgreSQL gets `postgres-2`, the next free port and its own volume, so two projects can each have a database.

## Remove a launch

**Remove…** in a launch's menu removes its container, or takes down the app, and forgets its passwords. Its volumes stay unless you tick **Also delete its data**. Its images stay either way; remove them from [Images](/docs/images).

## The catalog

| Template | Images | Ports |
|---|---|---|
| PostgreSQL | `postgres:18.7-alpine` | 5432 |
| MySQL | `mysql:9.7.4` | 3306 |
| MariaDB | `mariadb:12.3.4` | 3306 |
| SQL Server | `mcr.microsoft.com/mssql/server:2025-CU11-GDR1-ubuntu-24.04` | 1433 |
| MongoDB | `mongo:8.0.40` | 27017 |
| Valkey | `valkey/valkey:9.2.2-alpine` | 6379 |
| RabbitMQ | `rabbitmq:4.4.2-management-alpine` | 5672, 15672 |
| Apache Kafka | `apache/kafka:4.4.0` | 9092 |
| NATS | `nats:2.15.4-alpine` | 4222, 8222 |
| Mailpit | `axllent/mailpit:v1.35.1` | 1025, 8025 |
| RustFS | `rustfs/rustfs:1.1.0` | 9000, 9001 |
| Keycloak | `quay.io/keycloak/keycloak:26.8.4` | 8080 |
| Azurite | `mcr.microsoft.com/azure-storage/azurite:3.38.0` | 10000, 10001, 10002 |
| Azure Cosmos DB emulator | `mcr.microsoft.com/cosmosdb/linux/azure-cosmos-emulator:vnext-latest` | 8081, 1234 |
| Azure Service Bus emulator | `mcr.microsoft.com/azure-messaging/servicebus-emulator:2.0.1` with SQL Server | 5672, 5300 |
| Azure Event Hubs emulator | `mcr.microsoft.com/azure-messaging/eventhubs-emulator:2.2.1` with Azurite | 5672, 5300 |
| LocalStack | `localstack/localstack:2026.12.2` | 4566 |
| Aspire dashboard | `mcr.microsoft.com/aspire/dashboard:17.0.1` | 18888, 4317, 4318 |
| Jaeger | `jaegertracing/jaeger:2.23.0` | 16686, 4317, 4318 |
| Grafana OTEL-LGTM | `grafana/otel-lgtm:0.44.0` | 3000, 4317, 4318 |
| PostgreSQL with pgAdmin | `postgres:18.7-alpine` and `dpage/pgadmin4:9.20.0` | 5432, 5050 |
| Kafka with a UI | `apache/kafka:4.4.0` and `ghcr.io/kafbat/kafka-ui:v1.5.1` | 9092, 8080 |

The Service Bus and Event Hubs emulators, PostgreSQL with pgAdmin and Kafka with a UI are Compose files, so they launch as an app on the [Apps](/docs/apps) page.

SQL Server and the Service Bus emulator run on x64 PCs only, and MongoDB 8 needs a processor with AVX on x64. Apple's containers don't run health checks, so the Service Bus emulator, which waits for SQL Server's, can't launch there.

The catalog is [templates/catalog.json](https://github.com/IEvangelist/quayside/blob/main/templates/catalog.json) in Quayside's repository, and [templates/README.md](https://github.com/IEvangelist/quayside/blob/main/templates/README.md) explains how to add a template.

## Agents and scripts

The [MCP server](/docs/mcp-server)'s `templates` toolset lists the catalog and what's launched, and launches a template after asking you. An agent's launch opens its ports on 127.0.0.1 only and runs as a job in Activity. The agent gets connection strings with the passwords masked, and `show_in_quayside` can open a launch's connection panel for you. An agent can't accept a license or type a token, so launch SQL Server and the emulators with licenses from Quayside once, and LocalStack from Quayside each time.

From a terminal, [`quayside templates`](/docs/command-line) lists the catalog and what you've launched, and `quayside templates launch postgres` says what it will create, asks, launches it and prints its ports and connection strings with the passwords masked. `--name` picks the name, `--no-volume` skips keeping its data, and `--accept-license` accepts a template's licenses where a script can't answer the question. LocalStack's token is typed on the Templates page.

## Files Quayside keeps

Launches are listed in `templates.json` in Quayside's [data folder](/docs/install#files-quayside-keeps), with their ports, volumes and the values that aren't secret. Passwords and tokens are in the credential store under `Quayside/templates/<launch id>`. A template that's a Compose file is written to `templates/<launch id>/compose.yaml` in the data folder, beside a `.env` file without the passwords. When the Apps page runs it, it reads them from the credential store.
