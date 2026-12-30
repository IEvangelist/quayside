---
title: Command palette
description: Open the command palette with Ctrl+K to jump to any page, run an image, clean up, or open, restart and read the logs of a container by typing part of its name.
share: Ctrl+K reaches every page and container
---

The command palette goes to any page, runs actions and images, cleans up, and opens, starts, stops, restarts or removes a container by name. Press <kbd>Ctrl</kbd> <kbd>K</kbd> from anywhere in Quayside, or select **Search or run a command…** in the middle of the title bar. It works on the first-run screen too, before you've chosen an engine.

::shot command-palette-empty | The command palette with nothing typed: the containers to open, the newest images to run and the shop app, before Actions

## Finding a command

Type part of a command or container name. The list keeps every command whose name contains what you typed, ignoring case and accents, so "stor" finds **Go to Storage** and "api" finds **Open shop-api-1**. Commands also answer to the words people use for them: "prune", "clean" or "free up space" finds the cleanups, "docker run" finds **Run a Container…**, and "labs" finds **Open Labs** and every Labs switch. A container's **Open** matches its image too, so "nginx" finds the containers that run nginx. Commands that have a shortcut show it on the right. If nothing matches, the palette says so.

::shot command-palette | The command palette filtered to "shop", offering to open, stop, restart and read the logs of each of the shop app's containers

## With nothing typed

With nothing typed, the palette lists:

1. On a container's page, a section named after the container, with **Rename**, **Duplicate**, **Commit** and **Export** for it (see [Containers](/docs/containers#rename)), and with AI on, the explanations you could ask for.
2. Up to five commands you ran from the palette, newest first, under **Recent**. Quayside keeps their names on this computer.
3. The first eight containers to **Open**, running ones first.
4. The six newest images here to **Run**, each opening the [Run a Container](/docs/containers#run-a-container) dialog.
5. Each app to **Open**.
6. Then the **Actions**, **Go to** and **Extensions** groups.

Labs switches (**Turn On** and **Turn Off**) and templates (**Launch**) stay out of the list until what you type matches them.

## Commands in the palette

Once you type, matches are grouped in this order:

| Group | Commands |
|---|---|
| Explain | Shown only when AI is on. Up to eight explanations you could ask for right now: the assists on the current screen, such as **Explain Why It Stopped** for an exited container, and the latest failed jobs from Activity |
| Go to | Every page: **Go to Containers**, **Go to Apps**, **Go to Images**, **Go to Builds**, **Go to Volumes**, **Go to Networks**, **Go to Ports**, **Go to Storage**, **Go to Sandboxes**, **Go to Engines**, **Go to Security**, **Go to AI**, **Explore Registries**, **Deploy with Aspire**, **Open Diagnostics**, **Open Engine Compatibility**, **Open Settings** and **Open Labs**, plus **About Quayside** and **Check for Updates** (**Update to** the new version when one is available, or **Restart to Update** once it's downloaded). Pages behind a Labs flag join while it's on, such as **Go to Windows Containers** and **Go to Devices** |
| Actions | On an app's page, **Start Watching** or **Stop Watching** and the app's name, when the app has watch rules (see [App details](/docs/app-details)). Then **Run a Container…**, **Pull an Image…**, **Build an Image…**, **Sign In to a Registry…**, **Trace a Request…** and **Check a Port…** while an engine is in use. The cleanups follow: **Remove Stopped Containers…**, **Remove Unused Images…** and **Remove Unused Volumes…** open their confirmation on [Storage](/docs/storage), **Remove Unused Networks…** on [Networks](/docs/networks), and **Clear Build Cache…**, where the engine has a build cache, on Storage too. Each confirmation says what goes, and when there's nothing to remove, a notification says so instead. Then **Show Activity**, **Pause Live Updates** or **Resume Live Updates** (see [Live updates](/docs/accessibility#live-updates)), **Collapse Sidebar** or **Expand Sidebar**, **Switch to** each other engine that's ready and each [remote engine](/docs/engines#remote-engines) not in use, **Add a Remote Engine…**, **Use Light Theme**, **Use Dark Theme** and **Match Windows Theme** (named for your OS) |
| Extensions | With [Quayside extensions](/docs/extension-api) on in Labs, **Open** and each page an extension adds, and the commands of extensions given `palette:commands`, each with the extension's name beside it |
| Containers | For each container on the current engine: **Open** and its name, which shows the image beside it; **Start** or **Stop**; **View Logs of**; **Restart** while it runs; **Open Debug Shell in** while it runs; and **Remove…**, which asks first, as its row menu on Containers does. Then **Rename**, **Duplicate**, **Commit** and **Export** for each (see [Containers](/docs/containers#rename)). Actions the engine can't do, like renaming on Apple's containers, aren't listed |
| Images | **Run** and each image on the engine that has a tag, newest first, with its size beside it |
| Apps | **Open** and each app |
| Labs | **Turn On** or **Turn Off** and each [Labs](/docs/labs) feature |
| Templates | **Launch** and each template that runs on the engine in use |

A group lists at most 50 matches; type more of the name to find the rest.

The palette doesn't search individual settings. Use **Open Settings** and then <kbd>Ctrl</kbd> <kbd>F</kbd> to search them. See [Settings](/docs/settings).

## Keyboard

| Keys | Does |
|---|---|
| <kbd>Ctrl</kbd> <kbd>K</kbd> | Open the palette |
| <kbd>↑</kbd> <kbd>↓</kbd> | Move through the list |
| <kbd>Enter</kbd> | Run the highlighted command and close the palette |
| <kbd>Esc</kbd> | Clear what you typed, or close the palette when the field is empty |

Selecting a command with the mouse runs it too. If starting or stopping a container fails, a notification says why.

> [!TIP]
> Press <kbd>?</kbd> anywhere outside a text field, or <kbd>Ctrl</kbd> <kbd>/</kbd> anywhere, for the full list of shortcuts. See [Keyboard shortcuts](/docs/keyboard-shortcuts).
