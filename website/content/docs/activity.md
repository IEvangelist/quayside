---
title: Activity and notifications
description: The status bar, the Activity panel for pulls, builds and long jobs, in-app and system notifications, the recent log and the connection banner.
share: Long jobs run in the background and report back
---

Long work in Quayside, such as pulling, pushing or building an image, runs in the background while you carry on. The status bar along the bottom of the window shows what's running, and the Activity panel shows each job's progress and how it ended. Open the panel with **Activity** at the right end of the status bar, press <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>A</kbd>, or type "Show Activity" in the command palette.

::shot activity | The Activity panel over the Images page, pulling node:24-alpine with a bar for each layer

## The status bar

From left to right, the status bar shows:

- The Quayside version, which opens Settings > About.
- The engine's lamp, name, version and state, such as Ready, Reconnecting… or Not responding. Hover over it to see why the engine can't be reached.
- While [live updates are paused](/docs/accessibility#live-updates), **Live updates paused** with **Resume**.
- While an update downloads, its version, and once it's ready, **Restart to update**.
- A sparkle that opens the [AI page](/docs/ai), shown only while AI or the MCP server is on. Its tooltip says where each one stands.
- The recent log and the keyboard shortcuts button.
- The Activity button. While a job runs, it shows the job's title and progress instead, with a count of any others.

## The Activity panel

The **Activity** tab lists jobs, newest first.

| Job | Progress shown |
|---|---|
| Pull and push | Overall percentage, bytes moved of the total, and a bar for each layer as it waits, downloads (or uploads), verifies and extracts |
| Build | One segment per Dockerfile step, which step is running, and its last few lines of output |
| Watch rebuild | The same as a build, for rebuilds started by an app's Watch tab |
| Request trace | The step a [trace](/docs/networks#tracing-a-request) is on, then whether the target was reachable, with **View Trace** to open it where it started |
| Export a container's files | Overall percentage and the bytes written of the container's size, such as "45 MB of about 168 MB", then the bytes written. Without a size, the bar slides and counts the bytes |
| Engine setup and other tasks | The last lines of output, such as an Aspire publish from [Deploy](/docs/deploy) |
| Agent actions | Anything an agent does through the [MCP server](/docs/mcp-server) after you allow it, with "asked by" and the agent's name |

A running job shows how long it has been going and a cancel button (an X). When it ends, the row shows when it finished and what happened: "3 layers pulled.", "Built in 12 steps (9 cached).", "Cancelled.", or the error. A failed job offers **Explain This Failure** when AI is on. **Clear Finished** removes everything that isn't still running.

The **Notifications** tab keeps the last 100 notifications, newest first, until you select **Clear Notifications**. Each keeps its notification's button, such as **Run…**, for as long as the button does what it says. A button that stops working gives way to a line saying why: **Tag…**, for one, opens a dialog on the image's page, so once you leave that page the tab says to tag the image from Images.

::shot a11y-gaps-1-notifications | The Notifications tab keeping a notification's Tag… button

## Notifications in the app

When something finishes or fails, a notification appears in the corner of the window. Successes and other messages close after 6 seconds, and errors stay until you dismiss them. Many carry a next step, such as **Run…** after a pull, which opens the [Run a Container](/docs/containers#run-a-container) dialog for the image, **View Build** after a failed build, or **Sign In…** when a registry turns a pull down. Up to 3 show at once, and every one is also kept on the Notifications tab, with its next step.

## System notifications

When the Quayside window isn't in the foreground, it can also send a system notification through Windows, macOS or Linux. Choose which events send one in [Settings](/docs/settings) > Notifications, where every switch is on by default.

::shot settings-notifications | Switches for system notifications, finished jobs, failed jobs and the engine not responding

| Switch | Covers |
|---|---|
| Windows notifications (named for your OS) | Whether Quayside sends any system notifications. In-app notifications always appear |
| When a job finishes | Pulls, pushes, builds, engine setup and other actions that succeed |
| When a job fails | Jobs and actions that end in an error |
| When the engine stops responding | The engine dropping its connection. Quayside keeps retrying |

## The recent log

The scroll icon beside the shortcuts button opens Quayside's recent log: the engine commands, registry requests and app calls it made, newest first, with each one's time, duration and result. Choose **Everything** or **Failed**. A red count on the icon marks failures since you last looked, and a failed app call and the engine command under it count once. **Open Log Folder** opens the log files, and **Open Diagnostics** opens the full call log in [Diagnostics](/docs/diagnostics).

A call Quayside made on its own, such as a read for metrics export, carries a **Background** chip, and a failed one doesn't add to the red count. The recent log reads Quayside's call log every 15 seconds while it's closed and every 3 while it's open, and not at all while Quayside is in the tray or minimized or live updates are paused.

## The engine connection banner

If Quayside loses the engine, a bar appears at the top of the page: "Can't reach" and the engine's name, with the reason and a note that lists may be out of date while Quayside keeps trying. **Try Again** reconnects now, and **Restart Engine** restarts it after you confirm. While the engine restarts, the bar says so and reminds you that containers with a restart policy come back on their own.
