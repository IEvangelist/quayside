# Changelog

Each release's section becomes its GitHub release notes, the "What's new" text in Quayside's update dialog and a section of the website's release notes, so write for people using the app: what they can do now, in plain words. [docs/releasing.md](docs/releasing.md#write-the-release-notes) describes the shape.

## [Unreleased]

## [0.15.1] - 2027-01-01

Quayside 0.15.1 is the first release that goes to the Microsoft Store on its own, for x64 and Arm64 PCs, alongside the installers. It also moves the Documentation button into each page's header, puts a language menu in the title bar, and fixes a D-Bus deadlock on Linux.

### In the Microsoft Store

Quayside is in the [Microsoft Store](https://apps.microsoft.com/detail/9NGZ6NBPP5SG) ([44357ff](https://github.com/IEvangelist/quayside/commit/44357ffc), [3ecf03a](https://github.com/IEvangelist/quayside/commit/3ecf03ac)).

- The Store's copy installs with no SmartScreen prompt, and the Store keeps it up to date. `winget install 9NGZ6NBPP5SG --source msstore` installs it from a terminal. From this release on, Arm64 PCs get a package of their own instead of running the x64 one.
- It keeps its settings in the same `.quayside` folder as the installers, and `quayside` works in a terminal as soon as it's installed. [Install](https://ievangelist.github.io/quayside/docs/install#microsoft-store) lists what's different about it.

### Other changes

- The Documentation button moved from the title bar to each page's header, beside Refresh, so the docs link sits with the page it's about ([075ed10](https://github.com/IEvangelist/quayside/commit/075ed10f)).
- The title bar has a language button in its place. It shows the current language's short code, such as EN or DE, and opens the language list from any page ([075ed10](https://github.com/IEvangelist/quayside/commit/075ed10f)).
- Searching Settings for "lang" and then picking a language no longer hides the Language setting. A row a search found stays while the search is the same, even after its words change language ([075ed10](https://github.com/IEvangelist/quayside/commit/075ed10f)).
- **New Dockerfile** on the Builds page and in the command palette now asks where to save the file, then opens an empty Dockerfile in the editor, ready to type in with completion. The dialog of starters is gone ([d6ef1d5](https://github.com/IEvangelist/quayside/commit/d6ef1d5d)).

### Other fixes

- On Linux, Quayside uses zbus 5.19.3 and 6.12.0, which fix a deadlock that could stop it answering on D-Bus ([RUSTSEC-2026-0752](https://rustsec.org/advisories/RUSTSEC-2026-0752.html), [0c125f0](https://github.com/IEvangelist/quayside/commit/0c125f08)).

## [0.15.0] - 2026-12-31

Quayside 0.15.0 is about writing Dockerfiles. The Dockerfile workbench becomes an editor that completes base images and tags from the registries you use and checks the file as you type, with a panel under it that optimizes, secures and validates the Dockerfile before you build, and **+** on the Builds page starts a new one from what's in your project's folder. A container's Network tab also shows what the container talks to.

### Write Dockerfiles in Quayside

The Dockerfile workbench is an editor now: opening a Dockerfile from the Builds page opens it there ([50eb2d0f](https://github.com/IEvangelist/quayside/commit/50eb2d0f)).

- **+** on the Builds page, **New Dockerfile…** in its Dockerfiles section and **New Dockerfile…** in the command palette create a Dockerfile in a folder you choose. When Quayside finds a project it knows in the folder, the first starter is the Dockerfile Containerize a Folder drafts for it; there's also one for each language, a static site served by nginx, a multi-stage skeleton and an empty file. Each starter shows its preview and what Quayside's checks find in it, and none has problems or warnings. Create adds the starter's `.dockerignore` when the folder has none, never replaces a file, and opens the new Dockerfile in the editor ([5a2e6f8e](https://github.com/IEvangelist/quayside/commit/5a2e6f8e)).
- The editor colors Dockerfile syntax, folds each stage, heredoc and long instruction, and has search and replace, multiple cursors, go to line, comments with Ctrl+/ and Format with Shift+Alt+F. Resting the pointer on an instruction, or Ctrl+Shift+Space, shows what it does and what catches people out ([50eb2d0f](https://github.com/IEvangelist/quayside/commit/50eb2d0f)).
- Quayside checks the editor's text as you type. A problem or warning underlines its instruction's keyword, every finding puts its lamp in the gutter, and its card offers Fix, Explain and, for Docker's own build checks, Skip This Check. A fix changes the editor's text, and Undo in the status row, or Ctrl+Z in the editor or the panel, takes it back. F8 and Shift+F8 move between problems and tell a screen reader which one it is ([50eb2d0f](https://github.com/IEvangelist/quayside/commit/50eb2d0f), [205b86c0](https://github.com/IEvangelist/quayside/commit/205b86c0), [69b25150](https://github.com/IEvangelist/quayside/commit/69b25150)).
- The Findings, Optimize, Security, Validate and Learn tabs sit in a panel under the editor, one line a finding. Drag the bar between them or use its arrow keys, maximize the panel with a click, and fold it to its tabs with Ctrl+Shift+M. Quayside remembers its height and whether it was folded ([ebceae51](https://github.com/IEvangelist/quayside/commit/ebceae51), [205b86c0](https://github.com/IEvangelist/quayside/commit/205b86c0)).
- Ctrl+S saves the Dockerfile with its own line endings. When the file changed on disk since the editor read it, Save asks first, with Compare, Reload From Disk and Overwrite, and coming back to Quayside offers Reload. Build… saves before it opens the build dialog ([50eb2d0f](https://github.com/IEvangelist/quayside/commit/50eb2d0f)).
- Unsaved text and its undo history wait while you use the rest of Quayside, Recent Dockerfiles marks those files Unsaved, and Quayside asks first when closing its window would lose them ([50eb2d0f](https://github.com/IEvangelist/quayside/commit/50eb2d0f)).
- Containerize a Folder drafts Go and Rust images on Debian 13, and builds Go with the newest release, since `go.mod`'s `go` line is the oldest Go that builds the module. The smaller base images Quayside suggests are on Debian 13 too ([cba07fd6](https://github.com/IEvangelist/quayside/commit/cba07fd6), [f53d2d51](https://github.com/IEvangelist/quayside/commit/f53d2d51), [9afac756](https://github.com/IEvangelist/quayside/commit/9afac756)).

### Completion from the registries you use

- The editor completes as you type: instructions and snippets, parser directives and BuildKit's check names, each instruction's flags and their values, `--mount` keys and values, the ARG and ENV a line can use, stages, files in the build folder for COPY and ADD, and base images, tags and digests. Images come from your engine, a built-in list of official images, Docker Hub, Quay, Microsoft Artifact Registry, GitHub and the registries you signed in to, each labeled with where it came from. Tags list newest first with when each was pushed and its size ([0a572f90](https://github.com/IEvangelist/quayside/commit/0a572f90), [2c56bd82](https://github.com/IEvangelist/quayside/commit/2c56bd82)).
- Hovering an image on a FROM line shows when its tag was pushed, its size and platforms, whether your engine has it and its latest scan's counts; hovering a variable shows where it's declared and its default ([0a572f90](https://github.com/IEvangelist/quayside/commit/0a572f90)).
- **Settings** > **Builds** > **Suggest images from registries while you type** is on by default. Off, completion asks no registry anything. Organizations can lock it with the `imageSuggestions` key ([e5740993](https://github.com/IEvangelist/quayside/commit/e5740993)).

### Optimize, secure and validate before you build

- The Optimize tab shows the last build of the file: its slowest steps, and each step's time or `cached` at the end of the line that ran it ([a35a828a](https://github.com/IEvangelist/quayside/commit/a35a828a)).
- The Security tab finds credentials written into a Dockerfile, keys and `.env` files copied into the image, downloads that skip their certificate check, and steps that run with the host's network or every privilege ([d86fa5ce](https://github.com/IEvangelist/quayside/commit/d86fa5ce), [4343a3fa](https://github.com/IEvangelist/quayside/commit/4343a3fa)).
- A base image past its end of life gets a warning, from endoflife.date's dates for Node.js, Python, Go, .NET, Java, PHP, Ruby, Debian, Ubuntu and Alpine, and Fix moves it to the newest supported version of the same variant. A Debian release that only Debian LTS still fixes gets a note ([d86fa5ce](https://github.com/IEvangelist/quayside/commit/d86fa5ce)).
- The Security tab shows whether the base image is pinned, with Pin to Digest, and its last vulnerability scan, with a button that pulls and scans it ([a35a828a](https://github.com/IEvangelist/quayside/commit/a35a828a)).
- The Validate tab runs BuildKit's own checks on the text in the editor, as `docker build --check` does, and marks the warnings Quayside's checks find too. It needs Docker with Buildx 0.15 or later ([d86fa5ce](https://github.com/IEvangelist/quayside/commit/d86fa5ce), [a35a828a](https://github.com/IEvangelist/quayside/commit/a35a828a)).

### See what a container talks to

A container's Network tab has a new **Connections** section. It lists what connects to the container and what the container connects to: other containers, the engine host and outside addresses, with the port, what usually runs there, how many connections are open now and when each was last seen. Quayside looks every 5 seconds while the tab is open, from a small `busybox` helper that joins the container's network, so it works with any image. The first time, **Pull Helper and Watch** pulls the helper; leaving the tab removes it ([f020275b](https://github.com/IEvangelist/quayside/commit/f020275b)).

### Website

- The docs site has a [screenshot gallery](https://ievangelist.github.io/quayside/docs/gallery) under Reference. It lists every screenshot in the light and dark theme, grouped by the page that shows it, and an enlarged screenshot steps to the next or previous one with the arrow buttons or the Left and Right keys ([70aca5eb](https://github.com/IEvangelist/quayside/commit/70aca5eb)).
- On a phone, the docs site puts All docs and Copy page on one row, and All docs opens the page list across the whole screen with larger text ([72b6f796](https://github.com/IEvangelist/quayside/commit/72b6f796), [1b7c92a8](https://github.com/IEvangelist/quayside/commit/1b7c92a8)).
- The docs site's search box keeps its size on tablets, and shrinks to an icon where the header's links need the room ([5c1d5edb](https://github.com/IEvangelist/quayside/commit/5c1d5edb)).
- The docs site's screenshots no longer include blank captures of pages that hadn't finished loading, and they show scrollbars, so a dialog that scrolls looks like it does in the app ([72b6f796](https://github.com/IEvangelist/quayside/commit/72b6f796), [4501ac01](https://github.com/IEvangelist/quayside/commit/4501ac01)).
- Settings > Appearance and Accessibility on the website show the Containers page in each of its ten palettes, in the site's light or dark theme. Select one to enlarge it, and the arrow buttons or the Left and Right keys step through the rest. The screenshot gallery has them too ([84533e5d](https://github.com/IEvangelist/quayside/commit/84533e5d)).
## [0.14.0] - 2026-12-30

Quayside 0.14.0 follows through on the [0.12 retrospective](https://github.com/IEvangelist/quayside/blob/main/docs/retrospectives/0.12.md): pages and long lists draw faster, Quayside makes fewer engine calls and starts fewer processes, its window loads less JavaScript before it shows, and detail pages make room for their tabs in a small window. Someone new to containers finds **Run…** on Containers, the command palette runs containers and shows their logs, cleanups list what they remove, and image updates keep every setting and volume. Marketplace extensions also get pages of their own, a sandbox's flight record can go back to any moment of a run, and a template can launch with a newer tag of its image.

### Faster pages and lists

- The window stays responsive while a pull, push, build or agent's job reports its progress. Each report used to render the whole window again, up to 10 times a second, so a page with a few hundred rows stopped responding until the job ended. Now a report renders the job's line in the status bar and, while it's open, the Activity panel ([3a756162](https://github.com/IEvangelist/quayside/commit/3a756162)).
- A list longer than 120 rows draws only the rows on screen. Volumes with 501 volumes opens in about a third of a second where it took several seconds, and the window holds about a sixth of the memory for it. The keyboard, Select All, sorting and screen readers still reach every row ([c03fba1d](https://github.com/IEvangelist/quayside/commit/c03fba1d)).
- A container's CPU and memory update in their own cells, so each new sample no longer redraws the Containers table. With 300 running containers, the page went from keeping the window busy almost all the time to a few seconds of work a minute. The figures line up and keep room for their longest value, so the columns stay where they are ([c03fba1d](https://github.com/IEvangelist/quayside/commit/c03fba1d)).
- Tables keep the rows whose data didn't change when the page around them updates, after a selection, a refresh or a job's progress ([c03fba1d](https://github.com/IEvangelist/quayside/commit/c03fba1d)).
- Following a log takes a fraction of the time it did, so a container that logs once a second no longer keeps the window busy, and a Logs tab holding 50,000 lines takes a new line as quickly as one holding a thousand ([f77b07ff](https://github.com/IEvangelist/quayside/commit/f77b07ff)).
- A container that logs faster than Quayside can show no longer floods the window. The Logs tab gets at most 5,000 lines every 100 ms and keeps the newest; a row such as "Skipped 12,345 lines to keep up" marks where lines were left out, and the footer counts them. This applies to a container's logs, an app's and a Kubernetes pod's ([f77b07ff](https://github.com/IEvangelist/quayside/commit/f77b07ff)).
- While you read further up a log that holds as many lines as **Container log history** keeps, the lines you're reading stay where they are as the oldest are trimmed ([f77b07ff](https://github.com/IEvangelist/quayside/commit/f77b07ff)).
- Settings opens faster. Each group builds only its own sections, the heading and the list on the left show before them, and new data in one section redraws only that section ([1cf01e94](https://github.com/IEvangelist/quayside/commit/1cf01e94)).
- Typing in the Templates filter box updates the page's address once you pause, so each key draws the page once ([97660137](https://github.com/IEvangelist/quayside/commit/97660137)).
- Portability checks a large app about three times as fast, with or without your remote engines' columns ([16ee3520](https://github.com/IEvangelist/quayside/commit/16ee3520)).
- Quayside reads 50 KB less JavaScript before its window first shows. The welcome page, and code that only other pages use, load when they're needed ([4d7d2993](https://github.com/IEvangelist/quayside/commit/4d7d2993), [0326d9dd](https://github.com/IEvangelist/quayside/commit/0326d9dd)).

### Run a container from Containers, and a palette for everyday work

Containers has a **Run…** button. It lists the images already on the engine, newest first, and searches Docker Hub, Quay and Microsoft's registry as you type, and choosing one opens the Run a Container dialog. With no containers yet, the page offers **Run…** and **Templates** ([5b3b64e7](https://github.com/IEvangelist/quayside/commit/5b3b64e7)).

- The Pull an Image dialog has **Pull and Run**, which opens the Run dialog while the image downloads. **Run Container** waits for the pull to finish. A finished pull's notification offers **Run…** where it offered **View Images** ([5b3b64e7](https://github.com/IEvangelist/quayside/commit/5b3b64e7)).
- The Run dialog shows the name and the ports, and keeps the variables, volumes, command, limits, GPUs, restart policy and the rest under **More Options**, which lists what it holds. A section with something in it shows on its own, so editing a container shows the settings it has. At the smallest window the dialog fits without scrolling; it held 811 pixels of fields in a 448-pixel frame ([5b3b64e7](https://github.com/IEvangelist/quayside/commit/5b3b64e7)).
- With nothing typed, the command palette lists the commands you ran from it lately, then containers to open, images to run and apps, then its other commands. The first container used to be its 79th entry. Labs switches and templates join the list once what you type matches them ([5b3b64e7](https://github.com/IEvangelist/quayside/commit/5b3b64e7)).
- The palette has Run a Container…, which opens the same list, Run and each image's name, and View Logs of, Restart and Remove… for each container. It also has Remove Stopped Containers…, Remove Unused Images…, Remove Unused Volumes…, Remove Unused Networks…, Clear Build Cache… and Open Labs, and each cleanup opens the confirmation its page shows. Commands answer to the words people use for them, so "prune" finds the cleanups and "docker run" finds Run a Container… ([5b3b64e7](https://github.com/IEvangelist/quayside/commit/5b3b64e7)).

### Image updates keep every setting and volume

**Update and Recreate** and **Roll Back** put a container back on an empty anonymous volume and without its GPUs, devices, network aliases, host name and other settings, though the question before them said they kept its settings and volumes. A container recreated on its own now gets everything it was created with and mounts the same anonymous volumes, so a database run without `-v` keeps its data. The container Quayside puts back when a new one won't start gets the same. Compose services that Apply Changes recreates keep their anonymous volumes too, as `docker compose up` does ([e66ebf1e](https://github.com/IEvangelist/quayside/commit/e66ebf1e)).

Before you take an update, the image's Updates tab lists the containers it recreates, with any setting a container can't keep, such as `--publish-all` or a fixed address. A sandbox stays on the image you reviewed. The question before the update lists them too ([df388ce3](https://github.com/IEvangelist/quayside/commit/df388ce3)).

### Small windows

In a window shorter than 760 pixels, such as the smallest, 960 by 640, detail pages fold their facts into one line under the header, which opens them. A container's tabs start about 240 pixels down instead of at the bottom of the window, and its Logs tab shows the newest lines without scrolling. The sidebar's rows are shorter, so it shows 13 of its 16 pages instead of 8, and every group keeps its heading and first two pages in view, even with every Labs page on ([29274ff7](https://github.com/IEvangelist/quayside/commit/29274ff7)).

Focus mode (Ctrl+Shift+F) is remembered for each tab: leave a container's Logs in focus mode and every container's Logs opens that way, while its Inspect tab doesn't. In the smallest window it shows 15 lines of a log, up from 13 ([29274ff7](https://github.com/IEvangelist/quayside/commit/29274ff7)).

- An app's tabs stay on one line at the smallest window instead of wrapping and hiding **Notes**. A row of tabs that doesn't fit scrolls sideways and fades at the edge that has more ([97660137](https://github.com/IEvangelist/quayside/commit/97660137)).
- Below 1,100 pixels wide, the Networks page opens on its list. The network map never shrinks its names below 11 pixels: when it doesn't fit, it opens at its top left, and you pan to the rest ([97660137](https://github.com/IEvangelist/quayside/commit/97660137)).

### Fewer engine calls and process starts

- At startup, Quayside shows the engine you use as soon as it answers, rather than waiting until it has looked for every engine on the computer. The others join the engine switcher when they answer, and until then the switcher says Quayside is still looking for them ([c8f1746f](https://github.com/IEvangelist/quayside/commit/c8f1746f)).
- Coming back to Quayside's window no longer reads every list again. The page you're on reads its own list once it's 30 seconds old, so what you changed in a terminal still shows ([c8f1746f](https://github.com/IEvangelist/quayside/commit/c8f1746f)).
- Apps and Sandboxes start about half as many container lists, since lists asked for at the same moment share one answer. A container that keeps restarting has the list read every 10 seconds after its first 30, rather than every 2 ([c8f1746f](https://github.com/IEvangelist/quayside/commit/c8f1746f)).
- Quayside asks up to four WSL distros at once when it looks for Docker Engine in them. The Apps list parses a compose file again only when it changes, the Security page reads only each scan's totals, and the Docker API endpoint starts its connections to the engine when the first client connects ([c8f1746f](https://github.com/IEvangelist/quayside/commit/c8f1746f)).
- Images, an image's page and Settings no longer ask for Quayside's cluster's status every 30 seconds. On Windows each ask started `wsl.exe`, which took about a second on a busy PC. The status now comes from WSL's registry entries, and only once a cluster in a WSL distro is set up. An image's menu reads it as the menu opens, and the command palette only when nothing has read it yet ([f4ed788c](https://github.com/IEvangelist/quayside/commit/f4ed788c), [cad89014](https://github.com/IEvangelist/quayside/commit/cad89014)).
- A Kubernetes app's page and the Apps page follow the namespace's pods with one `kubectl get pods --watch`, and read the app again when a pod changes. An app's page left open starts 2 kubectl processes a minute instead of 24, and Apps 2 instead of 12 ([f4ed788c](https://github.com/IEvangelist/quayside/commit/f4ed788c)).
- A stopped cluster in containers no longer holds one of Quayside's workers while its status checks the API server, and its status reads the engine's volumes and networks at most once a minute ([f4ed788c](https://github.com/IEvangelist/quayside/commit/f4ed788c)).
- With Podman on another computer in use, Quayside reads its containers, what they use, its images, volumes and networks through Podman's API over connections it keeps open, as it does for Docker Engine, instead of signing in over SSH for each read. On Windows, a minute on the Containers page signed in 24 times and now signs in at most twice. The Engines page reads a remote engine that isn't in use the same way, and signs in to it at most once a minute, where it signed in up to 12 times. Without the host's Podman socket, reads go over SSH as before ([4f768ee1](https://github.com/IEvangelist/quayside/commit/4f768ee1), [5193b873](https://github.com/IEvangelist/quayside/commit/5193b873)).
- Checking remote engines shows each one's state as soon as its host answers, so a host that's off no longer holds every card for up to 20 seconds. A card Quayside hasn't read yet says **Checking** until then ([4f768ee1](https://github.com/IEvangelist/quayside/commit/4f768ee1)).
- The Devices page reads usbipd-win as soon as a device is plugged in or removed, and otherwise every 30 seconds instead of every 3 ([4f768ee1](https://github.com/IEvangelist/quayside/commit/4f768ee1)).
- A GPU container's Stats tab keeps one `nvidia-smi` running while it shows, instead of starting one every 2 seconds ([4f768ee1](https://github.com/IEvangelist/quayside/commit/4f768ee1)).
- Quayside reads WSL's distros from the registry instead of starting PowerShell, an engine that fails starts PowerShell only when its error names a WSL plug-in, and the Engines page asks WSL which distros run less often. A remote engine's round trip, measured every 30 seconds, redraws only the lamps that show it ([4f768ee1](https://github.com/IEvangelist/quayside/commit/4f768ee1)).
- The status bar's recent log stops reading Quayside's call log while the window is in the tray or minimized and while live updates are paused, and reads it every 15 seconds while it's closed, down from every 4. Diagnostics reads it every 3 seconds unless **Live** is on, down from every second, and a new read no longer draws every row again ([7baa4007](https://github.com/IEvangelist/quayside/commit/7baa4007)).
- Pages that sample CPU, memory, GPUs, energy or USB devices also stop while the window is in the tray or minimized, as do Insights' checks, the Models page's scan for model servers and the AI page's check for agents' calls ([7baa4007](https://github.com/IEvangelist/quayside/commit/7baa4007)).
- With metrics export on, Quayside takes containers, stats, images and volumes from what the window already read, and reads the engine itself at most twice a minute, in the tray too. It read all four every 15 seconds before ([7baa4007](https://github.com/IEvangelist/quayside/commit/7baa4007)).
- Calls Quayside makes on its own, such as reads for metrics export, now show in Diagnostics' call log and the status bar's recent log with a **Background** chip. Both used to leave them out. Type `background` in the call log's filter to list them. They aren't sent to OpenTelemetry ([7baa4007](https://github.com/IEvangelist/quayside/commit/7baa4007)).
- While an agent calls an MCP gateway server's tools without a break, Quayside reads its sandbox's egress log at most every 10 seconds and once after the calls stop, instead of every 2 to 3 seconds. On WSL Containers each read is a process ([abb13d78](https://github.com/IEvangelist/quayside/commit/abb13d78)).
- Images, an image's page and Explore no longer ask the engine for its sandbox runtimes until the Run dialog opens ([5b3b64e7](https://github.com/IEvangelist/quayside/commit/5b3b64e7)).

### Cleanups say what they remove

Cleanups say what they remove before they do it, and what they freed after. Remove Unused and Remove Untagged on Images, Remove Stopped on Containers, and Remove Unused on Volumes and Networks, from their own pages and from Storage, list each item with its size and a total, then what stays and why: pinned, in use, part of Quayside's Kubernetes cluster, or kept so an update can be rolled back. Only the listed items go, and the notification gives the count and the space freed, such as *Removed 3 images, freed 387 MB*. Clear Cache says what it freed too. Remove Stopped now keeps the containers of Quayside's Kubernetes cluster, which it used to delete with the rest ([5d65b842](https://github.com/IEvangelist/quayside/commit/5d65b842)).

### Scrub through a sandbox's flight record

A sandbox's flight recorder can now go back to any moment of a run, while the sandbox is still running ([#103](https://github.com/IEvangelist/quayside/issues/103), [8a7d36a6](https://github.com/IEvangelist/quayside/commit/8a7d36a6)).

- Press a point on the **Flight Recorder** tab's lanes to put a playhead on the nearest event and mark its row in the list. A refused request or a failed command opens as well. Drag across the lanes to list only the events in that stretch of time ([8a7d36a6](https://github.com/IEvangelist/quayside/commit/8a7d36a6)).
- While something is picked, the lanes and list hold still and new events wait behind **Jump to Live**, which counts them. The address keeps what's picked, so going back returns to it ([8a7d36a6](https://github.com/IEvangelist/quayside/commit/8a7d36a6)).
- From the keyboard, the lanes are a slider: the arrow keys move by event, Shift with them by a step of time, Home and End go to either end, Enter starts and ends a stretch, and Esc lets go. A screen reader reads the time and the event at the playhead ([8a7d36a6](https://github.com/IEvangelist/quayside/commit/8a7d36a6)).
- Pointing at the lanes shows the time under the pointer and the CPU and memory then ([8a7d36a6](https://github.com/IEvangelist/quayside/commit/8a7d36a6)).
- In **Settings** > **Developer tools** > **Sandboxes**, you can set how large each record may grow (4 MB unless you change it, up to 1,024 MB), how many events the tab loads (2,000, up to 50,000) and how far Shift and an arrow move the playhead (30 seconds). An organization can set or lock them as `flightRecordMb`, `flightEventsShown` and `flightStepSeconds` ([8a7d36a6](https://github.com/IEvangelist/quayside/commit/8a7d36a6)).

### Keyboard and focus

- The sidebar's page links show their focus ring again. The box around each link cut off the ring drawn outside it, so a focused link showed only two dots at its corners, or nothing ([5b8fac07](https://github.com/IEvangelist/quayside/commit/5b8fac07)).
- Deploy's commands, and the Dockerfile, Compose file, devcontainer.json and Containerize views, show a focus ring when you tab to them. The box that scrolls the code now takes focus, in place of the code inside it, whose ring that box cut off ([5b8fac07](https://github.com/IEvangelist/quayside/commit/5b8fac07)).
- Other focus rings that a list or cell cut off show whole too: the Built from, Transparency log and Workflow run links on an image's Trust tab, and in Windows contrast themes, a build's steps and the steps of setting up Windows containers ([dd4e055b](https://github.com/IEvangelist/quayside/commit/dd4e055b), [5ff32b32](https://github.com/IEvangelist/quayside/commit/5ff32b32)).
- When they can't run, **Remove Unused** on Networks and Volumes, **Remove Stopped** on Containers, **Clean Up** and **Check for Updates** on Images, and **Trace a Request…** stay reachable from the keyboard, and their tooltip says why, such as "No unused networks". **Remove Untagged Images…** says "None untagged" ([97660137](https://github.com/IEvangelist/quayside/commit/97660137)).
- While you type in a terminal, shortcuts that use Ctrl or Alt go to the shell: Ctrl+K deletes to the end of the line instead of opening the command palette, Ctrl+B reaches tmux, and Ctrl+J or Ctrl+2 no longer leave the page and end the session. F6 moves focus out of the terminal, and the shortcuts work again ([5b8fac07](https://github.com/IEvangelist/quayside/commit/5b8fac07)).
- Focus stays where you put it while something finishes loading. Tabbing to Cancel while a debug shell starts no longer sends your next Enter to the shell, and the same holds in Dive and Dredge, the AI assistant, Explore's search box and Diagnostics' call log ([5b8fac07](https://github.com/IEvangelist/quayside/commit/5b8fac07)).

### Extension details

Selecting an extension in **Extensions** > **Marketplace** opens a page for it, with its publisher, exact pull count, newest version and last update, **Install** or **Open**, and **View on Docker Hub**. Its tabs show what the extension's image labels say, read from Docker Hub without pulling the image: screenshots, the publisher's long description, links, the Extensions SDK version, its source, the changelog and recent versions. The labels' HTML shows as plain text, and screenshots load from Docker's copies on `desktop.docker.com` ([dfcf88c6](https://github.com/IEvangelist/quayside/commit/dfcf88c6)).

### Newer template versions

**Check for Newer Versions** on the Templates page finds templates whose image has a newer tag of the same kind, such as PostgreSQL `19.0-alpine` after `18.7-alpine`, and marks them on their rows. The Launch dialog then lets you pick the newer tag instead of the one Quayside tested, and warns when it's a new major version. With automatic update checks on under **Settings** > **Images**, the page checks as it opens; with them off, it asks no registry until you press the button ([1746a00f](https://github.com/IEvangelist/quayside/commit/1746a00f)).

### Other changes

- Every list page has the same **Refresh** button, with when its list was last read beside it. Sandboxes, Storage and Move now use it, and on Ports, Models, Tests and Engines it replaces the header's **Check Again**: it reads the page again and asks each port, model server, test session or engine again, as <kbd>F5</kbd> does there. **Check Again** stays where it runs a check again, such as a setup checklist or a page's findings ([97660137](https://github.com/IEvangelist/quayside/commit/97660137)).
- The engine update notice has **Open Settings**, and comes only for the engine in use. An update for another engine shows in **Settings** > **Engines** and on its tile on the Engines page, with **Release Notes** and **Update to** the new version ([97660137](https://github.com/IEvangelist/quayside/commit/97660137)).
- Filter boxes grow with the window, so their hints show in full, and the hints on Apps and Ports are shorter ([97660137](https://github.com/IEvangelist/quayside/commit/97660137)).
- The list on the left of Settings keeps the group and section you're on in view as you scroll or follow a link, also with several groups expanded in the smallest window ([1cf01e94](https://github.com/IEvangelist/quayside/commit/1cf01e94)).
- Windows containers, Resource saver, Linux machines, Local domains and Alert rules get their Settings sections once their feature is on in **Settings** > **Labs**. Until then the list leaves them out, and a link to one of them opens Labs at that feature's switch. Local domains still shows while it's off when a certificate authority it made is left to remove ([1cf01e94](https://github.com/IEvangelist/quayside/commit/1cf01e94)).
- A microVM sandbox without an agent starts with 1 GB of memory instead of 2 GB, so an idle one holds about 82 MB of this computer's memory instead of about 102 MB. One made before this release whose memory you never set starts with 1 GB too. **Ports and Limits** still gives it more, and agents' sandboxes keep 4 GB ([16ee3520](https://github.com/IEvangelist/quayside/commit/16ee3520)).
- A microVM's commands run through a small program of Quayside's own instead of a Perl script, which takes a few MB off an idle microVM of any size ([16ee3520](https://github.com/IEvangelist/quayside/commit/16ee3520)).
- The Aspire dashboard template runs Aspire 17.0.1 (`mcr.microsoft.com/aspire/dashboard:17.0.1`) instead of 13.6.5, and shows the Aspire logo ([642b89e6](https://github.com/IEvangelist/quayside/commit/642b89e6), [fe517f14](https://github.com/IEvangelist/quayside/commit/fe517f14)).
- Contributors describe a change in a file of its own in `changes/` instead of editing CHANGELOG.md, and each release gathers those files into its notes ([changes/README.md](https://github.com/IEvangelist/quayside/blob/main/changes/README.md), [a9764872](https://github.com/IEvangelist/quayside/commit/a9764872)).

### Other fixes

- Turning on **Live** in Diagnostics' call log no longer stops the view with "This view hit a problem". New calls appear as they come, and turning Live off holds the list still again ([7baa4007](https://github.com/IEvangelist/quayside/commit/7baa4007)).
- A command an agent runs with `exec_in_container` or `exec_in_sandbox` is stopped when it passes its time limit. Until now Quayside only stopped waiting, and a hung build or test kept running in the container. Quayside starts the command through the container's `sh`, sends it and what it started TERM at the limit, and KILL 5 seconds later. In a container without `sh` it can still only stop waiting, and tells the agent the command may be running ([#71](https://github.com/IEvangelist/quayside/issues/71), [da65bb8e](https://github.com/IEvangelist/quayside/commit/da65bb8e)).
- Opening a terminal in a microVM sandbox no longer stops the sandbox. The program that runs a microVM's commands failed on every new terminal, which ended each command running in it and shut the microVM down ([16ee3520](https://github.com/IEvangelist/quayside/commit/16ee3520)).
- An MCP gateway server always stops after its idle time, and an agent's call that comes just as it stops no longer fails with "stopped during the call". A tool's call count on disk can't go back to an older number when calls end together ([d74df8dd](https://github.com/IEvangelist/quayside/commit/d74df8dd)).
- Right after Quayside starts, a sandbox's request for a host you already answered no longer shows as waiting again, and an agent's request that was withdrawn doesn't come back ([0612566c](https://github.com/IEvangelist/quayside/commit/0612566c)).
- `quayside sandbox new --folder` on a network share names the share, such as `\\fileserver\team\shop`, and says a sandbox shares folders on this computer's own drives. It used to name `UNC\fileserver\team\shop` and call it not a full path ([f229d2d6](https://github.com/IEvangelist/quayside/commit/f229d2d6)).
- A stable test port stays open when the next test container takes it over. A database tool connected to it keeps its connection to the old container, and new connections reach the new one. On macOS the next container never got the port while a tool was connected. A port another program holds is tried again every few seconds while a test container wants it, where before it failed for good ([f1cae6bd](https://github.com/IEvangelist/quayside/commit/f1cae6bd)).
- The Ports page asks a port again when another container takes it over, instead of showing the last app's status and page title for up to a minute ([8b5dd011](https://github.com/IEvangelist/quayside/commit/8b5dd011)).
- Automatic image update checks wait while live updates are paused, and a check that came due meanwhile runs once you resume ([e66ebf1e](https://github.com/IEvangelist/quayside/commit/e66ebf1e)).
- After an update or a roll back, the notification about containers it couldn't recreate says "2 containers weren't recreated" rather than "wasn't" ([e66ebf1e](https://github.com/IEvangelist/quayside/commit/e66ebf1e)).
- On rootless Podman, **Duplicate** works for a container on a network you made. It used to stop and say the copy could only join that network when it was created ([e03ac159](https://github.com/IEvangelist/quayside/commit/e03ac159)).
- What you type right after opening the command palette, in the first moments after Quayside starts, now goes into its search instead of being lost while its commands load ([3d2b1993](https://github.com/IEvangelist/quayside/commit/3d2b1993), [7de3643e](https://github.com/IEvangelist/quayside/commit/7de3643e)).
- A tooltip on a control near the page's left edge, such as a log line's chevron in the smallest window, stays inside the page instead of covering the sidebar's links ([a42947c8](https://github.com/IEvangelist/quayside/commit/a42947c8)).
- A detail page, such as a sandbox's, a container's or a volume's, keeps room under its last panel when you scroll to the end. A tab taller than the window used to run its content right to the status bar ([98013e58](https://github.com/IEvangelist/quayside/commit/98013e58)).
- Diagnostics and Tests offer Open in Dashboard only while Quayside's Aspire dashboard is running. Before, the button showed after the dashboard stopped and opened a page that wouldn't load ([ce4272af](https://github.com/IEvangelist/quayside/commit/ce4272af)).
- Notifications appear to the left of Ask Quayside's panel instead of over its question field and **Send**, and with the Activity panel open they no longer land on the sidebar ([97660137](https://github.com/IEvangelist/quayside/commit/97660137)).
- Move to Another Engine wraps a long image name inside its card instead of cutting it off ([97660137](https://github.com/IEvangelist/quayside/commit/97660137)).
- Dates, times and short numbers follow the language you chose instead of the system's in Builds, Explore, Ports, Models, alert rules, Pull an Image, a Quayside extension's calls and Local domains: with Deutsch chosen they read "30.12.2026" and "1,2 Mio." rather than "12/30/2026" and "1.2M" ([4b9ab733](https://github.com/IEvangelist/quayside/commit/4b9ab733)).
- Lists inside sentences are joined the way each language joins them, so three services read "web, api and worker" rather than "web and api and worker", and Japanese and Chinese get their own list punctuation ([4b9ab733](https://github.com/IEvangelist/quayside/commit/4b9ab733)).
- Page headings keep their icon in every language, and Kubernetes, Sandboxes, Extensions and Move to Another Engine have one now. The Extensions page's title has the same puzzle icon as its sidebar link ([4b9ab733](https://github.com/IEvangelist/quayside/commit/4b9ab733), [dfcf88c6](https://github.com/IEvangelist/quayside/commit/dfcf88c6)).
- The docs site's engine compatibility matrix fits its column at every window size. A link written into a cell no longer stretches the table past the page, and when the column is too narrow for six columns, each workflow shows as a card. A cell with two notes, such as Windows Containers' **Yes (CI) (its service, which your account may start)**, shows both instead of a stray parenthesis ([e0d8d406](https://github.com/IEvangelist/quayside/commit/e0d8d406)).

## [0.13.0] - 2026-12-30

Quayside 0.13.0 sorts Settings into groups you can move between, so you no longer scroll one page of 30 sections to find a switch. The six machine-translated languages leave Labs and are always in the language picker. Choices in Settings sit on one row again, the Aspire dashboard template pulls from its current repository, and Quayside's cluster on Podman starts again after it's stopped.

### Settings in groups

The list on the left of Settings now holds About, General, Appearance, Engines, Images and storage, Networking, Developer tools, Organization and Labs, and selecting one shows only its sections. The chevron beside a group lists its sections without leaving the one you're in, and selecting a section there opens its group at that section. Search still looks through every group, and links that name a section, such as `/settings?section=docker-api`, open its group ([566e9484](https://github.com/IEvangelist/quayside/commit/566e9484)).

### Languages out of Labs

Deutsch, Español, Français, 日本語, Português (Brasil), 中文（简体） and the pseudo-locale are always in **Settings** > **Appearance** > **Language**, and **System** picks one of them when it's your OS's language. An organization that wants English sets the `language` setting to `en`. A policy that names `features.preview-languages` now lists it as a key Quayside doesn't know ([1059fd14](https://github.com/IEvangelist/quayside/commit/1059fd14)).

### Other fixes

- Choices in Settings, such as Proxy's System, Manual, PAC Script and Off, sit on one row instead of a padded block, and wrap only when the row doesn't fit ([566e9484](https://github.com/IEvangelist/quayside/commit/566e9484)).
- The Aspire dashboard template pulls `mcr.microsoft.com/aspire/dashboard:13.6.5` instead of the old `mcr.microsoft.com/dotnet/aspire-dashboard` repository. The image is the same ([1f714851](https://github.com/IEvangelist/quayside/commit/1f714851)).
- On Podman, Quayside's cluster in containers starts again after it's stopped. Podman gave each node a new address every time it started, and k3s stops when its node's address in the cluster isn't the container's, so the cluster never stayed up. Each node now starts on the address it was made with. A cluster that already failed this way may stop and start k3s a few more times before it settles ([89508816](https://github.com/IEvangelist/quayside/commit/89508816)).

## [0.12.1] - 2026-12-30

Quayside 0.12.1's interface comes in six more languages, machine-translated for now and turned on in Labs. Dialogs grow with the window and keep their title and buttons in view, the Kubernetes page says why a cluster doesn't answer and gets Quayside's own back, and most of the gaps the accessibility conformance report found are fixed. A new MCP gateway in Labs runs other publishers' MCP servers for your agents in sandboxes and asks you before their tools run, Portability checks apps and containers against your remote engines, and fixes from a fifth security review cover what agents can run, Windows containers' setup and the Docker API.

### Six more languages (Labs)

With **Preview languages** on in **Settings** > **Labs**, Quayside's interface comes in Deutsch, Español, Français, 日本語, Português (Brasil) and 中文（简体）. GitHub Copilot wrote the first translations, Azure AI Translator translates text added after them, and native speakers haven't checked them yet ([9c2d472f](https://github.com/IEvangelist/quayside/commit/9c2d472f)).

- The languages and the **Pseudo-locale** now cover Images, Kubernetes, Linux machines, Models, Pods, Ports, Security, Storage, Templates, Tests, Volumes, Networks, Windows containers, extensions' pages and the welcome screen, and Quayside's own menus, toasts, notifications, form messages and keyboard shortcuts. Switching languages changes them without a reload ([c04cde64](https://github.com/IEvangelist/quayside/commit/c04cde64)).
- Text from engines and Quayside's backend, such as an engine's errors and notification bodies, stays in English, and so does the website.
- A button or link whose name says more than it shows, such as **Test** for "Test Ubuntu-24.04", starts its name with the words it shows in every language, so voice control finds it by what it says ([7597f625](https://github.com/IEvangelist/quayside/commit/7597f625)).
- Longer text has room: severity pills, About and its history, Apps' status lamps and a WSL distro's name wrap rather than run out of their boxes, and the log level column fits the language's longest level ([6dc00390](https://github.com/IEvangelist/quayside/commit/6dc00390)).

### Dialogs that fit their content and the window

- Dialogs use more of a large window and fit a small one. Confirmations stay compact, forms such as **Run** and **Pull** get more room, and explorers, diffs and logs take most of the window. A dialog taller than the window scrolls only its body, and its title and buttons stay in view. While a dialog is open, notifications appear at the top of the window, clear of its buttons ([0f51ef33](https://github.com/IEvangelist/quayside/commit/0f51ef33)).
- Deleting or removing several containers, images, volumes or networks lists each one in its own row, with the first 12 characters of a 64-character id, and keeps any it leaves alone in the list with the reason, such as "In use by shop-db-1, so it stays". A part of Quayside's Kubernetes cluster says in its row that the cluster can't start without it. The title and the button count only what goes. Before the volumes confirmation opens, Quayside asks the engine which containers use each volume ([0f51ef33](https://github.com/IEvangelist/quayside/commit/0f51ef33)).
- The Networks list has checkboxes, and **Remove…** removes the selected networks together, leaving built-in networks and ones in use ([0f51ef33](https://github.com/IEvangelist/quayside/commit/0f51ef33)).
- Opening a dialog over a list of hundreds of rows no longer renders the whole list again. With 500 volumes that took about 4 seconds, and the confirmation now opens in about a quarter of a second ([0f51ef33](https://github.com/IEvangelist/quayside/commit/0f51ef33)).

### MCP gateway (Labs)

With **MCP gateway** on in **Settings** > **Labs**, Quayside runs other publishers' MCP servers for your agents and asks you before their tools run ([orbstack/orbstack#2056](https://github.com/orbstack/orbstack/issues/2056), [rancher-sandbox/rancher-desktop#9118](https://github.com/rancher-sandbox/rancher-desktop/issues/9118), [ffaafb37](https://github.com/IEvangelist/quayside/commit/ffaafb37)).

- **Add Server…** under **MCP servers** on the AI page searches the MCP Registry. Before anything downloads, a review shows the package or image the server runs, the hosts its sandbox can reach, the folders it gets and the secrets it needs.
- A local server runs in a sandbox of its own, recorded by that sandbox's flight recorder. It starts when an agent first calls one of its tools and stops after 10 minutes without a call. Its secrets go from Windows Credential Manager, your Keychain or your keyring into its environment and nowhere else. A remote server is reached over HTTPS, and when it wants you to sign in, Quayside opens your browser for its OAuth sign-in and keeps the tokens in the same store.
- `quayside mcp --gateway` gives an agent each server's tools as a toolset named after the server, such as `github.create_issue`, which the agent loads when it needs it. Agent setup adds `--gateway` while the flag is on.
- Each tool is **Off**, **Ask First** or **Allow**, set on the server's page. **Ask First** shows the server, the tool and the exact arguments before the call goes through. Calls pass the same consent and IT policy as Quayside's own tools, with the scope `mcp:<server>`.
- A server's page lists its tools and how much of an agent's context they take, its calls with the agent that made each one and what you answered, and its settings: name, secrets, idle time and the hosts it can reach. Its sandbox is marked as the server's on the Sandboxes page.
- Every call goes to the call log and to OpenTelemetry with the server's secrets masked. The gateway adds about 5 ms to a call, and an idle server's flight recorder runs nothing until the server is used again.

### Portability for remote engines and containers

Portability's checks reach the remote engines you've added and single containers, so you know what won't run before you switch engines or move something ([1aae3e5a](https://github.com/IEvangelist/quayside/commit/1aae3e5a)).

- Each remote engine you've added has a chip, a card and a column of its own on an app's Portability tab, after this computer's engines. Its verdicts come from what its last connection test read of its host: its processor, whether the engine is rootless, its cgroups, its runtimes and its GPUs. Checking still asks the host nothing.
- A remote engine's column names what can't work there: folders and files an app mounts from this computer, an image that doesn't come for the host's processor, GPUs on a host without NVIDIA's runtime, and `build:` on Podman, which builds on its host. Published ports say they open on the host, such as `build-box:8080`, and that **Forward to This Computer** brings them here.
- **Check Images** asks each image's registry which processors it comes for, when a remote host's processor isn't this computer's. A remote engine that hasn't been tested since you added it says *Not checked* for what depends on its host, with **Test Connection…**.
- Switching to a remote engine asks first when an app on the engine in use won't start there as it's written, and names what's in the way, such as the folder it mounts.
- Containers have a **Portability** tab too. Where a copy can fix a finding, **Duplicate with This Changed…** opens Duplicate with the change filled in: ports on 127.0.0.1, a setting another engine refuses taken out, or a restart policy WSL Containers can apply.
- **Move** goes to and from remote engines, and **Move Here** on the Engines page offers what's on a remote engine too. Before anything moves, Move lists each image and volume that crosses SSH with its size, and folders from this computer stay a blocker there.
- On Podman, a container's kernel parameters are read from the command that made it, so the `sysctls` row says what it found instead of *Not checked*.
- `quayside check --engine` and the MCP server's `get_portability` take a remote engine's name.

### A cluster that doesn't answer

- When kubectl can't reach a cluster, the Kubernetes page says why in place of its content, and kubectl's own words stay under **Details**: nothing answers at the address, no answer in time, no route to it, a certificate the context doesn't trust, credentials the cluster refused or that expired, or a name that doesn't resolve. Each comes with **Try Again** and **Switch Context**, and the Apps page's Kubernetes notice says the same ([835cc9e2](https://github.com/IEvangelist/quayside/commit/835cc9e2)).
- For Quayside's own cluster, the page says what's wrong with it. **Start Cluster** starts a stopped one with each step shown as it runs, and the page loads when the API server answers. **Repair** makes the network of a cluster in containers again after a prune removed it, as k3d made it, and keeps what the cluster stores. **Reset Cluster…** makes it again, empty, when a container or volume of it is gone, and **Set Up Again…** follows a WSL distro that was unregistered ([835cc9e2](https://github.com/IEvangelist/quayside/commit/835cc9e2)).
- **Start it when I open Kubernetes**, under **Start Cluster** and in **Settings** > **Kubernetes**, has the page start a stopped cluster on its own. The command palette offers **Start Quayside's Cluster** while it's stopped, `quayside cluster` says why the cluster can't start, and `quayside cluster start` makes a missing network again before it starts it ([835cc9e2](https://github.com/IEvangelist/quayside/commit/835cc9e2)).

### Accessibility

- A tooltip stays while the pointer is on its control or on the tooltip, or focus is on its control, even while a log scrolls beside it or you click somewhere else. Esc closes it ([f00307a3](https://github.com/IEvangelist/quayside/commit/f00307a3)).
- What you could only drag also works with clicks. Right-click a column header, or press Shift+F10 on it, for **Wider**, **Narrower** and **Fit to Content**. **Dock width** in Ask Quayside's header has **Wider**, **Narrower** and **Default Width**, and a graph's toolbar has pan buttons beside its zoom buttons ([f00307a3](https://github.com/IEvangelist/quayside/commit/f00307a3)).
- An app's graph marks each network's dots with the network's letter as well as its color, its legend pairs each letter with the network's name, and a screen reader hears which networks each service is on ([f00307a3](https://github.com/IEvangelist/quayside/commit/f00307a3)).
- The Run dialog labels each column of ports, variables and volumes, and a screen reader names each field by its column and row, such as "Host port 2" ([f00307a3](https://github.com/IEvangelist/quayside/commit/f00307a3)).
- Removing a saved log query leaves **Undo** in its place for 10 seconds, which puts it back where it was ([f00307a3](https://github.com/IEvangelist/quayside/commit/f00307a3)).
- With a Preview language on, the window says it's in that language once the language has translations, and English left in a sentence with a link or formatting is marked as English for screen readers ([f00307a3](https://github.com/IEvangelist/quayside/commit/f00307a3)).
- Add Remote Engine's **User** field says it holds a user name, for autofill and assistive technology ([f00307a3](https://github.com/IEvangelist/quayside/commit/f00307a3)).
- Every page sets the window's title, and a detail page's starts with what it shows, such as "shop-api-1 · Container · Quayside", so screen readers and the task switcher name it ([d89cdfcb](https://github.com/IEvangelist/quayside/commit/d89cdfcb)).
- **Single-key shortcuts** in **Settings** > **Keyboard** turns off the shortcuts that are one key without Ctrl or Alt, such as `?`, for speech input and keys pressed by accident. Ctrl+/ still shows the shortcuts, and the shortcuts sheet says where the setting is. An organization can set it with `singleKeyShortcuts`. `[` and `]` in a container's files act only with focus in the Files tab ([d89cdfcb](https://github.com/IEvangelist/quayside/commit/d89cdfcb)).
- An agent's request and the assistant's approval cards say so when 20 seconds are left and offer **More Time**, which adds 2 minutes, up to 10 times. The agent or the assistant waits for the new deadline ([d89cdfcb](https://github.com/IEvangelist/quayside/commit/d89cdfcb)).
- Activity's **Notifications** tab keeps each notification's button while it still works, and says why once it doesn't ([d89cdfcb](https://github.com/IEvangelist/quayside/commit/d89cdfcb)).
- **Pause Live Updates**, in the command palette and beside the Stats tab's charts and the Engines page's tiles, holds lists, lamps and charts still until **Resume**, and nothing reads an engine on its own meanwhile. The status bar says they're paused ([d89cdfcb](https://github.com/IEvangelist/quayside/commit/d89cdfcb)).
- A terminal's cursor stops blinking when **Motion** is **Reduce** in Settings, not only when your OS asks for reduced motion ([d89cdfcb](https://github.com/IEvangelist/quayside/commit/d89cdfcb)).
- The command palette has **Go to Sandboxes**, and **Go to Windows Containers** while Windows containers is on in Labs ([d89cdfcb](https://github.com/IEvangelist/quayside/commit/d89cdfcb)).

### Every engine at once

- The tile of the remote engine in use on the **Engines** page counts its ports forwarded to this computer, with a lamp for any that are reconnecting or that the host refused. The count opens the Ports page, and reading it asks the engine nothing ([5ec0a5a3](https://github.com/IEvangelist/quayside/commit/5ec0a5a3)).

### microVM sandboxes (Labs)

- A microVM sandbox starts about 100 ms sooner, in about half a second, and an idle one holds 14 MB less of this computer's memory. One with more than 3 GB of memory, as every coding agent's sandbox has, holds about 60 MB less. Quayside makes a copy of NVX's initramfs with only what a sandbox's boot runs, which adds 5 MB to the runtime in its data folder ([23bfa460](https://github.com/IEvangelist/quayside/commit/23bfa460)).

### Security

A fifth security review found these in what agents can run, Windows containers' setup, offline bundles and the Docker API ([c6d4f577](https://github.com/IEvangelist/quayside/commit/c6d4f577)).

- Kubernetes YAML is read as Podman reads it. A field in another case (`HostNetwork`) or behind a merge key (`<<:`) got past `play_kube`'s check, and so did settings only Podman has: a claim backed by a disk or folder on the host (`volume.podman.io/device`), a device resource (`podman.io/device=/dev/sda`), a seccomp, AppArmor or SELinux setting from this computer, `procMount: Unmasked`, and annotations such as `io.podman.annotations.volumes-from` and `run.oci.*`. Agents are refused each of them, **Play Kubernetes YAML…** lists each one first, a field written twice in different case is refused, and Podman gets the YAML Quayside checked, written out again, from the window, the MCP server and the Docker API.
- An agent's `run_container` with `devices` asks every time, naming each device, and takes only the paths `list_usb_devices` shows for a USB device attached now. A disk, `/dev/mem` or the whole USB bus is refused. It used to take any path under `/dev`, and **Allow Changes** let it through without asking. `attach_usb_device` asks every time too.
- An agent's `start_app`, app actions and `rebuild_dev_container` run only the files you were asked about. Quayside hashes the compose file, its env files, `.env`, override files, and `extends` and `include` targets, or devcontainer.json and the files it names, when it asks, reads them again just before the run, and refuses it if any changed, naming the file. A service whose `network_mode` reaches past the app's own networks is refused for agents, as `run_container` refuses it: `host`, which used to ask, and options such as `container:`, `ns:` and `slirp4netns:`, which used to pass.
- Setting up Windows containers no longer reuses a data root someone else made first. Any account can make a folder in `C:\ProgramData`, and setup kept one it found there, with the permissions and `daemon.json` in it. Setup now keeps the data root only when SYSTEM and Administrators own it and no one else has access, moves anything else aside with a timestamp and says so on the page, makes a new one only they can open, and writes `daemon.json` fresh. A data root that 0.12.0 set up passes the check, so its images and containers stay. Removing the engine with its data deletes only a data root that passes, and never follows a link inside it.
- Quayside uses its Windows engine's pipe only while the engine's own service serves it, as SYSTEM. While the service rested, another account could serve a pipe by that name, and detection, the Docker API endpoint and Resource saver would have talked to it. The setup page and the engine switcher now say who holds it, and Quayside sends it nothing.
- Installing an offline bundle hashes the scanners' databases again as it unpacks them, so a bundle changed after its check installs nothing.
- When your organization limits registries, the Docker API checks Docker's plugin pulls, upgrades and pushes, and Swarm's service creates and updates, against the list by the plugin or image they name. They used to pass unchecked.
- On Linux, Quayside's D-Bus library is updated for [RUSTSEC-2026-0740](https://rustsec.org/advisories/RUSTSEC-2026-0740) and [RUSTSEC-2026-0741](https://rustsec.org/advisories/RUSTSEC-2026-0741): one crafted message could cut Quayside off from D-Bus or use up its memory ([bcef9763](https://github.com/IEvangelist/quayside/commit/bcef9763)).

### Other fixes

- Pull counts in **Extensions** > **Marketplace** are Docker Hub's exact counts. Its catalog rounds them, so Disk Usage showed 100K where Docker Hub counts 2,482,628 pulls, and the most pulled extensions tied. Quayside now reads each extension's exact count from Docker Hub when the Marketplace opens and keeps it for a day. A card shows the catalog's figure as Docker Hub writes it ("100K+ pulls") until its count arrives, **Most Pulled** orders by the exact counts, and **Name** sorts alphabetically ([632e5bc9](https://github.com/IEvangelist/quayside/commit/632e5bc9)).
- [Traces from your tests](https://ievangelist.github.io/quayside/docs/testcontainers#the-handler-in-net) now says to set .NET's trace handler on `TestcontainersSettings.OS`, before the first builder, and the .NET sample does. Testcontainers for .NET keeps one Docker client for each endpoint, so the handler given to a builder with `WithDockerEndpoint`, as 0.12.0 said, never reached it, and no request carried the test's trace ([1ff1b21a](https://github.com/IEvangelist/quayside/commit/1ff1b21a)).
- Ports forwarded from a Podman engine on another computer no longer stop while their container runs. Podman can report a container's stop after it has started again, so Quayside checks the engine's containers before it stops a forward. When a container starts again with its port published on another number, its old forward stops, and Forward This App's Ports forwards the new one ([0756a8e8](https://github.com/IEvangelist/quayside/commit/0756a8e8)).
- Copying a machine no longer fails with "The import stopped reading" when the import has everything it needs and finishes before the copy's last bytes, as tar does at an archive's end ([c32a8aa0](https://github.com/IEvangelist/quayside/commit/c32a8aa0)).
- An app's **Watch** tab says "and 2 more" after the files a sync copied, where it said "and 2 mores" ([04f4bdc7](https://github.com/IEvangelist/quayside/commit/04f4bdc7)).
- The image, volume and network pages agree with their numbers, such as "1 container still uses it", a built-in network says "Built-in" as the Networks list does, and removing one volume says "this volume" ([796feed8](https://github.com/IEvangelist/quayside/commit/796feed8)).

### Other changes

- The docs have an [accessibility conformance report](https://ievangelist.github.io/quayside/docs/accessibility-conformance) in the VPAT® 2.5 format: each WCAG 2.2 Level A and AA criterion, how far Quayside meets it, and the audit, tests or code behind the answer ([341bfebf](https://github.com/IEvangelist/quayside/commit/341bfebf)).
- Quayside reads 28 KB less JavaScript before its window first shows, which leaves room for this release's features: startup is 885 KB of its 900 KB budget. The Activity panel, the MCP confirmation dialog and the picture an empty search shows load once Quayside is idle, or the moment one is needed before then ([649a8f83](https://github.com/IEvangelist/quayside/commit/649a8f83)).
- The Templates page has filters beside its filter box: **All**, **Containers** or **Apps**, a category, and **Filters** for templates that run on this computer, have a web page, need no sign-in, have no license to accept or that you've launched, each saying how many templates it would show. **By Name** and **By Download Size** sort the catalog as one list. The filters that are on show as chips with **Clear Filters**, and **Back** keeps them. On a PC where some templates can't run, the page starts on those that can ([501b0a67](https://github.com/IEvangelist/quayside/commit/501b0a67)).
- The Networks and Volumes lists say where each one came from: the Compose app that made it, with *Its app has no containers* once none of the app's containers is left; *Part of Quayside's Kubernetes cluster*; or *Anonymous*, with the container that made it. Each row's menu opens that app, the Kubernetes page or the container. **Remove Unused** lists what it takes before you confirm. For networks it keeps any network a stopped container is on, and for volumes it takes only anonymous volumes no container uses, on every engine. Both keep the parts of Quayside's Kubernetes cluster, even while it's stopped, and removing one of them by hand warns that the cluster can't start without it. Removing an app with its volumes now removes the anonymous volumes its containers made too, as `docker compose down -v` does ([418c722f](https://github.com/IEvangelist/quayside/commit/418c722f)).
- The README and the website's front page show what 0.12.0 added: engines on other computers and the Engines page, sandboxes for coding agents, image updates, Kubernetes on every OS, Labs and managed settings. A docs page's links into Quayside now also open **Settings** > **WSL distros**, **Settings** > **Images** and **Diagnostics** > **Calls** ([a5ec7613](https://github.com/IEvangelist/quayside/commit/a5ec7613)).

## [0.12.0] - 2026-12-29

Quayside 0.12.0 reaches past the engine on your computer: Docker Engine or Podman on another machine runs over SSH with its ports forwarded here, and a new Engines page shows every engine side by side. Coding agents get sandboxes with a flight recorder, image updates can be checked, verified and rolled back, and Compose apps convert to Kubernetes, which now runs on every OS. Windows containers, USB devices, microVM sandboxes and more arrive in Labs, off until you turn them on. It's the largest Quayside release so far, and [Quayside 0.12.0, the biggest release yet](https://ievangelist.github.io/quayside/blog/quayside-0-12-0) walks through it.

### Sandboxes for coding agents

A sandbox can start from a coding agent's preset now, and it records what happens in it ([docker/desktop-feedback#466](https://github.com/docker/desktop-feedback/issues/466), [orbstack/orbstack#2295](https://github.com/orbstack/orbstack/issues/2295), [623ae556](https://github.com/IEvangelist/quayside/commit/623ae556)).

- **New Sandbox** offers Claude Code, Codex CLI, GitHub Copilot CLI, OpenCode, Gemini CLI and Aider. Each comes with an image, the hosts it needs (its model's API, package registries and github.com), your project folder shared read-write, and the command that installs it. Its API key goes from Windows Credential Manager, your Keychain or your keyring into the sandbox's environment, and never into an image, a file or a log.
- A project with a `devcontainer.json` becomes a sandbox from its image or Dockerfile, ports, environment, workspace folder and `postCreateCommand`. Dev Container features aren't installed yet, and the review says so.
- Starting shows each step as it runs: the image, the egress gateway, the sandbox on its own kernel, its ports and the install command. **Run Claude Code** (or your agent) opens a terminal with the agent running in your project.
- Each sandbox has a page of its own. Its **Flight Recorder** tab shows commands, agents' tool calls, every request through the gateway with the ones it refused, changed files and CPU, on lanes over time and in a list you can filter and search, and exports as Markdown or JSON.
- The flight recorder reads the gateway's log and the sandbox's CPU, memory and network through the engine's own API every 15 seconds, rather than running the engine's `logs` and `stats` commands. Following a busy sandbox on Docker Desktop took 0.3 to 0.7% of a core, where the commands took 2.0 to 2.8%.
- When a sandbox tries a host that isn't on its list, a card asks you: **Allow Once**, **Always for This Sandbox** or **Deny**. The gateway takes the answer while the sandbox keeps running, and a request nobody answers stays refused.
- **Ports and Limits** opens a sandbox's ports on 127.0.0.1 and sets its CPUs, memory, swap and processes, and New Sandbox shares more folders, read-only unless you tick **Writable**. **Snapshots** saves the sandbox's disk before you let an agent loose, and puts it back after.
- An agent handed a sandbox gets `expose_port` and `get_flight_record` in the MCP server, and `quayside sandbox` gains `presets`, `new`, `expose` and `record`.

### Remote engines over SSH

- Docker Engine or Podman on another computer, such as a Linux build server, can be the engine. **Add Remote Engine…**, at the foot of the engine switcher, in **Settings** > **Remote engines**, on the welcome screen and in the command palette, takes a host from your SSH config or one you type, the user and port, and your SSH agent or a key file. See [Remote engines](https://ievangelist.github.io/quayside/docs/engines#remote-engines) ([orbstack/orbstack#222](https://github.com/orbstack/orbstack/issues/222), [podman-desktop/podman-desktop#15000](https://github.com/podman-desktop/podman-desktop/issues/15000), [12bc6582](https://github.com/IEvangelist/quayside/commit/12bc6582)).
- **Test Connection** shows each step as it finishes: the SSH client, signing in, the engine and its version, its API and the round-trip time, with a fix for the step that fails. Nothing is saved until the test passes.
- Quayside connects only to hosts whose key you trust. The first test of a host shows its key's fingerprint to compare with the host's own, and **Trust and Test Again** records it in Quayside's own `known_hosts` file, never in `~/.ssh`. Every `ssh` command runs with `BatchMode=yes`, so nothing waits for a password or a passphrase.
- A remote engine in use has a REMOTE chip in the engine switcher and the status bar, where a lamp shows the round trip to its host. Published ports link to that host.
- Folder mounts from this computer, moving the engine's data, setting its resources and restarting it are off with the reason. On Podman, so are builds and copying files from this computer, because its commands run on the host.
- Docker Engine reuses one SSH connection for its API calls, events and Docker API clients, and a list refresh doesn't sign in again. Each engine also gets a Docker context or Podman connection named after it, for your terminal.
- On Windows, a stopped or disabled OpenSSH Authentication Agent service is named in the test, with the command an administrator can run to start it.
- Agents can list remote engines and test one through the MCP server's new `remote` toolset.
- `quayside status` names a remote engine in use, and `quayside engines` lists it on a row of its own, with its host. `quayside engine use` switches to a remote engine by its name or ID.
- With the change timeline on, a remote engine's apps and containers keep timelines apart from those on this computer's engine of the same kind.
- Commands for Podman on another computer are quoted so that fish reads them as sh and bash do, and **SSH connects** checks that the account's login shell gives a quoted word back unchanged before Quayside sends it any command.

### A remote engine's ports on this computer

- **Forward to This Computer** brings a remote engine's published port to `localhost` here, over SSH with the engine's own sign-in. It's on each of the engine's rows on the Ports page, beside each port on a container's page, and on an app's page. A forwarded row reads `localhost:8080 -> build-box:8080`, and **Open in Browser** opens it here. A port the engine publishes only on its host's `127.0.0.1` forwards too. ([869d8e35](https://github.com/IEvangelist/quayside/commit/869d8e35))
- When the port is taken here, the forward listens on the next free one and the row says so: "localhost:8081, since 8080 is taken here". Forwards listen on 127.0.0.1 and ::1 only.
- **Forward This App's Ports** on an app's page keeps all of an app's ports forwarded, and those of its containers that start later. Quayside remembers the choice for each remote engine and app.
- A forward reconnects by itself when the connection drops, and stops with its container, when you switch engines and when Quayside quits. When the host refuses one, the row says why, such as "build-box refused the forward: AllowTcpForwarding is off there.", and what to change on the host.
- With local domains on, names such as `web.shop.localhost` open a remote engine's containers through their forwards. A name whose port isn't forwarded yet waits in the list, with the button that forwards it.
- `quayside ports forward` and `quayside ports unforward` do the same in a terminal, after saying what will listen here.

### Every engine at once

- A new **Engines** page has a tile for each engine, on this computer and remote: its lamp, version and where it runs, how many containers run, the disk it takes, CPU and memory with a line of each since the page opened, its last change, and its apps and containers. The tile of an engine that isn't running says why, and Quayside doesn't start it. ([296b925e](https://github.com/IEvangelist/quayside/commit/296b925e))
- Each tile has the engine switcher's button, such as **Use Docker Engine**, **Start** or **Wake Now**. **All Engines** at the top of the switcher and **Go to Engines** in the command palette open the page.
- **Move Here** on an app, container or image from another engine on this computer opens Move with it ticked and how it will run on the engine in use. Dragging a row onto the engine in use does the same.
- **Find on every engine** searches the containers and images of every running engine, names the engines that have an image, such as "postgres:17-alpine is on WSL Containers and build-box", and says which engines it didn't search and why. Typing in the command palette offers **Find on Every Engine**.
- The page reads each running engine every 10 seconds while it's open, and none while it's closed. Agents get `glance_engines` and `find_on_engines` in the MCP server's new `overview` toolset.

### Image updates you can inspect, verify and roll back

Quayside tells you when a newer image is published under an image's tag, shows what taking it changes and who signed it, takes it, and puts the old one back if it doesn't work out ([orbstack/orbstack#1753](https://github.com/orbstack/orbstack/issues/1753), [podman-desktop/podman-desktop#923](https://github.com/podman-desktop/podman-desktop/issues/923), [cdb90397](https://github.com/IEvangelist/quayside/commit/cdb90397)).

- **Check for Updates** on the Images page asks each image's registry which image its tag names now, without downloading anything. An **Updates** column says *Up to date*, *Update available* with when it was published, *Built here*, or *Can't check* with the reason, and **Has Update** narrows the list to the images with one. 100 images check in about 6 seconds.
- Containers on an image with an update show **UPDATE** beside the image, and Insights mention updates that fix critical vulnerabilities or aren't signed when the current image is.
- An image's new **Updates** tab compares the image you have with the newer one: their digests and dates, the download, the packages that change, the vulnerabilities it fixes and brings, and the settings that differ, each opening Compare. Nothing is pulled to find out.
- **Trust** checks who signed the newer image with cosign and shows the signer, its entry in Sigstore's transparency log, the source repository and commit it was built from, and its signed attestations. Quayside knows the signers of Chainguard's images, the Kubernetes images and Docker Hardened Images, and **Expect a Signer…** names one for anything else. **Get cosign** downloads a pinned, checksum-verified copy.
- **Update and Recreate** pulls exactly the image you previewed and replaces the containers on it, Compose apps through Apply Changes. The image it replaced is kept for 7 days, so cleanups skip it and **Roll Back** puts the tag and the containers back. With the change timeline on, each recreated container's Timeline tab records the update or the roll back, who asked for it, and the old and new image IDs.
- Before a container with a named volume is replaced, Quayside stops it and takes a save point of the volume. **Roll Back** offers to put that data back too, for a new version that changed its files in a way the old one can't read.
- Automatic checks, daily or weekly, are off until you turn them on in **Settings** > **Images**, and an organization can set or lock them with `imageUpdateChecks`.
- Agents can check for updates and read what one changes with `check_image_updates` and `get_image_update` in the MCP server's `images` toolset, and take one with `update_image`, which asks you first.
- `quayside images updates` checks from a terminal and lists each image's state with the containers on it, or prints JSON for scripts.

### Compose to Kubernetes

- **Preview for Kubernetes…** on a Compose app turns it into the Kubernetes objects that would run it: Deployments, StatefulSets for services that keep data in a volume of their own, Services, claims, ConfigMaps, Secrets, init containers, sidecars, probes from health checks and NetworkPolicies for its networks. Open it from the ship wheel in an app's header, its row menu on the Apps page or the command palette. ([02ffcf2f](https://github.com/IEvangelist/quayside/commit/02ffcf2f))
- A report lists each Compose feature whose meaning changes on the way, such as start order, bind mounts, images built on your computer, published ports, volumes and credentials, with a lamp, what Kubernetes does instead, and a choice. Each service sits beside the objects it becomes.
- **Deploy to ‹cluster›…** shows a server-side dry run's diff, object by object, and the steps it would take before it changes anything. Images built on your computer go straight into Quayside's cluster with no registry, or are pushed to one you name. Deploying again deletes what the app no longer has and leaves claims and their data alone.
- **Save as Kustomize Folder…** writes the objects with a README of what changes, keeps `secrets.yaml` out of git, and asks before replacing a file you changed.
- `quayside convert` prints the report, saves the folder with `--out` and deploys with `--deploy`. Agents get `convert_to_kubernetes` and `deploy_to_kubernetes` in the MCP server's `convert` toolset, and deploy only a conversion they were shown, by its `deploy_id`. Deploying asks you every time.

### Kubernetes on any OS

- Quayside's cluster runs on macOS and Linux too: **Set Up…** in **Settings** > **Kubernetes** makes it in containers on Docker Engine or Podman, with k3d, and on Windows offers that or its own WSL distro. Choose its k3s version, up to two agents and ports for LoadBalancer Services. **What will change** lists every download, container, volume and port first, and each step shows as it runs. Every port it publishes is on 127.0.0.1 only. See [Kubernetes](https://ievangelist.github.io/quayside/docs/kubernetes#quaysides-cluster). ([b8b9ecdd](https://github.com/IEvangelist/quayside/commit/b8b9ecdd))
- Each k3s version shows whether upstream still supports it, and **Upgrade…** moves the cluster to a newer one, keeping its workloads and data.
- **Run metrics-server** gives the cluster browser's nodes and pods CPU and Memory columns, each with a line of its recent readings, and a Kubernetes app's workloads show their CPU and memory too. Quayside reads them every 15 seconds, and only while they're on screen.
- Helm releases open to their history, values and manifest. **Upgrade…** checks your values against the chart's schema as you type and shows what changes, object by object, from a dry run on the cluster before anything happens. **Roll Back…** shows its diff the same way, **Uninstall…** asks first, and **Install Chart…** searches Artifact Hub and adds the chart's repository when Helm doesn't have it. Quayside gets a pinned Helm for you when you don't have one.
- Agents can list Helm releases, read a release's history and the cluster's CPU and memory through the MCP server's new `kubernetes` toolset. Upgrading and rolling back a release show you the diff and ask every time.
- `quayside cluster` does the same from a terminal: `setup`, `start`, `stop`, `upgrade`, `reset`, `remove` and `load <image>`, each with `--json`, and `versions` lists the k3s releases without Quayside running. Setting up, upgrading, resetting and removing say what happens and ask first, unless given `--yes`.

### Test sessions

Each run of Testcontainers through Quayside's Docker API shows up on the new **Tests** page, with every container it made ([rancher-sandbox/rancher-desktop#2609](https://github.com/rancher-sandbox/rancher-desktop/issues/2609), [8eb1f5a9](https://github.com/IEvangelist/quayside/commit/8eb1f5a9)).

- A session's page puts its containers on one time axis, with when each was created, started, became ready and was removed, and how long it took to be ready. Its **Logs** tab follows the containers that are still there, and **Ports** lists what they published.
- Sessions go by their project's folder. Testcontainers for Go sends it, and for Java, .NET, Node.js and Python Quayside reads where the test process runs, on Windows and Linux. Each session says whether the tests removed their containers, Ryuk cleaned up after them, or containers were left behind, which **Remove Leftovers** removes.
- **Keep test containers and stable ports** in Labs adds Keep Containers, which holds back a run's removals, Ryuk's included, until you press **Release**, so you can look inside its containers after a failing test. A stable port gives a container port from an image the same address on `127.0.0.1` every run.
- `quayside tests` lists the sessions, and `quayside tests release` lets a kept one go. Agents get `list_test_sessions` and `release_test_session` in the MCP server's new `tests` toolset.
- Recording reads request headers and the engine's small answers, never request bodies, and adds a few microseconds to a request. **Settings** > **Test sessions** turns it off.

### Docker clients

- **Copy for…** beside each pipe in **Settings** > **Docker API** gives the `DOCKER_HOST` each client reads: four slashes for the docker CLI, Go, Java and Python, two for .NET. For Testcontainers for Node.js, which reads no pipe from `DOCKER_HOST`, it says to leave the variable unset and whether Quayside serves Windows' default pipe. The Tests page lists the same before your first run. ([b76185be](https://github.com/IEvangelist/quayside/commit/b76185be))
- Quayside reads a pipe however it's written (`npipe:////./pipe/…`, `npipe://./pipe/…`, `npipe://localhost/pipe/…` or with backslashes) in `DOCKER_HOST`, Docker contexts, `podman info` and a remote engine's socket. A `DOCKER_HOST` set for Testcontainers for .NET no longer breaks the docker CLI, k3d and the other tools Quayside runs.
- A Docker client's request that carries a W3C `traceparent`, as tests with OpenTelemetry set up send, is recorded in the client's trace under the test's span, and OpenTelemetry export keeps that parent, so the Aspire dashboard shows a test's container work inside the test. Each container on the Tests page shows the trace it was created in, with **Copy trace ID** and **Open trace in the dashboard**.

### Portability

- An app's header says how it runs on each engine, such as *WSL Containers: 1 blocker* or *Docker: ready*, with Apple's containers and engines this computer can't run included. Each chip opens the app's new **Portability** tab on that engine. ([a7b249c8](https://github.com/IEvangelist/quayside/commit/a7b249c8))
- The tab checks every setting in the compose file that engines treat differently, such as `privileged`, `init`, restart policies, health checks, network modes, the Docker socket Testcontainers mounts, Windows paths, ports without an address, build secrets, volume drivers and GPUs. Each finding is a blocker, an issue, a note or *Not checked*, with why and what to change. Reading the file is all it does: nothing starts and no engine is asked anything.
- Some findings come with a change Quayside makes to the compose file, such as taking out `init: true` for WSL Containers or publishing ports on 127.0.0.1. You see the diff first, Quayside writes only those lines and keeps comments and quoting, and **Undo** puts the file back. The change timeline records both.
- Switching to another engine on this computer asks first when an app on the engine in use has a blocker on the new one, and **Move** shows each app's and container's verdict on the target, with what's in the way, before anything moves. With nothing in the way, both work as before.
- `quayside check` gives the same report in a terminal, for an app or a compose file, and works without Quayside running. With `--engine`, it exits with 1 when something stops the app there, so a CI job can fail on it. Agents read it with the MCP server's new `get_portability` tool in the `apps` toolset.

### Network Doctor

- **Diagnostics** has a **Network Doctor** tab that follows the way out from a container to a host on the internet, one hop at a time: the container, where the engine runs, your computer, the proxy and the host. It compares the DNS answers and TLS certificate chains each side gets, measures the largest packet that gets through, checks your computer's routes against container networks with VPNs included, and on Windows reads WSL's network settings, the Hyper-V firewall in front of WSL and the ports Windows reserved. ([e2dbb07a](https://github.com/IEvangelist/quayside/commit/e2dbb07a))
- The verdict names the hop where the way out breaks and offers fixes: trust the authority a company network signs HTTPS with, apply the proxy to the engine or pass it to new containers, move a network off a VPN's route with Suggest a Free Subnet, or copy the setting for DNS servers or a smaller MTU. Fixes list what will change before anything does, and nothing asks for administrator rights.
- Trace a Request has a **Through the Host** mode that runs Network Doctor from the container you're on. **Run Network Doctor** also appears on pulls that fail on the network, on Explore's errors and on failed traces to hosts outside your containers, with the host filled in.
- Agents can run it through the MCP server's new `run_network_doctor` tool, in the `network` toolset, and Ask turns to it when a container or a pull can't reach a host on the internet.

### Network settings

- **Settings** > **Network** chooses how Quayside finds a proxy: the system's settings (the default, as before), a manual proxy with a list of addresses that skip it, a proxy auto-config script on Windows and macOS, or no proxy at all. A line under the choice says how Docker Hub, GitHub Container Registry and Quayside's updates connect right now. On Windows, the system's settings now include **Automatically detect settings** and setup scripts. ([150491a9](https://github.com/IEvangelist/quayside/commit/150491a9))
- A proxy that asks for a user name and password gets them from **Sign In to Proxy…**; the password stays in your system's credential store. A proxy that wants Windows sign-in (NTLM or Kerberos) gets a clear message and a pointer to a relay such as Px.
- **Test** connects to Docker Hub, GitHub Container Registry and the update feed through your settings, step by step, and says what's wrong with the fix, including for settings you haven't saved yet.
- Quayside notices a network that inspects HTTPS with its own certificate authority, names the authority, and offers **Add This Certificate**. **Add Certificate…** adds a company's root certificate from a file, and Quayside trusts it alongside your system's.
- `docker`, `kubectl`, `helm`, `trivy`, `grype`, `syft` and `cosign` get the same proxy and certificates through `HTTP_PROXY`, `HTTPS_PROXY`, `NO_PROXY` and `SSL_CERT_FILE`.
- Diagnostics shows the proxy each of the usual addresses goes through and whether the network inspects HTTPS, and a registry that can't be reached says why, such as a proxy that asks for a sign-in.
- Engines get the proxy and certificates too. Under **Engines**, each engine has a row saying what it pulls through. For Docker Engine in a WSL distro, a Podman machine and Podman on Linux, **Apply…** first lists every file it writes and command it runs, and says which running containers stop if the engine restarts. Docker Desktop, OrbStack, Colima and other engines Quayside doesn't run say where to change theirs. WSL Containers has no proxy setting yet, and its row says so.
- Two new switches, off until you turn them on, pass the proxy and the added certificates to new containers, whether you run them, start an app, or an agent or Docker API client makes them: **Pass the proxy to new containers** sets `HTTP_PROXY`, `HTTPS_PROXY` and `NO_PROXY` without your proxy sign-in, and **Trust added certificates in new containers** mounts one bundle at `/etc/ssl/quayside/ca-bundle.crt` with `SSL_CERT_FILE` and the variables Python, curl, git and Node.js read. A container's own values win. The Run dialog says when they're passed in, and organizations can set and lock both.
- When a pull fails at the proxy or on a certificate the engine doesn't trust, an insight says so and opens Settings > Network, where the engine's row is. Agents can read the same through the MCP server's new `get_proxy_status` tool.

### Registry mirrors

- **Settings** > **Registries** has **Mirrors**: for Docker Hub and any other registry, a list of mirrors to try first, such as `mirror.gcr.io` or a pull-through project in your company's Harbor or Artifactory. Each mirror's lamp says whether it answers, and its row counts the reads it served. **Test** checks that a mirror connects, answers the registry API and has a small image, and offers **Add This Certificate** or a sign-in when one of those stands in the way. ([58e73f35](https://github.com/IEvangelist/quayside/commit/58e73f35))
- Quayside's own registry reads, such as Explore's tags, manifests and files, try each mirror in order and then the registry. A mirror that's down is skipped for 10 minutes, and when Docker Hub's website limits requests, the Tags tab lists Docker Hub tags through the mirrors.
- Under **Mirrors in engines**, **Apply…** writes the mirrors into `daemon.json` for Docker Engine in a WSL distro, which reads them again without stopping containers, and into `registries.conf.d` for Podman on Linux and in a Podman machine. Docker Desktop's row has the setting to paste into its settings. WSL Containers and Apple's containers have no mirror setting, and their rows say so.
- Organizations can set and lock each registry's mirrors with `registries.mirrors`, or only set where Quayside starts. Agents read the mirrors, and whether the engine uses them, in the MCP server's `get_proxy_status`.

### Allowed registries, signed images, organization reporting and offline bundles

For organizations that manage Quayside, and for computers without internet. ([4109a918](https://github.com/IEvangelist/quayside/commit/4109a918))

- `registries.allow` in your organization's policy now limits the registries Quayside takes images from: pulls, pushes, **Run** when the image isn't on the engine, every image a Dockerfile names, Compose apps, templates, the Docker API, agents and Explore. A refusal names the registry and the key, never the whole list. On Windows, the list Intune sets for WSL Containers limits that engine too. Images already on an engine still run.
- Explore marks a registry the policy leaves out with a ban and says why, cards say **Not allowed**, and **Pull** and **Run…** stay off for those images. The Pull and Run dialogs say so before anything starts.
- `registries.requireSigned` lets containers start only from images cosign verifies, keyless or with your keys, before the first start from Quayside, agents or the Docker API.
- **Organization reporting**, in Labs, sends your organization's collector a summary as OpenTelemetry metrics on the policy's schedule: the version, engines, counts, policy exceptions and vulnerability totals per image digest. Names stay on the computer unless the policy asks for them. **Settings** > **Organization** shows each report exactly as it went, with **Send Now** and **Preview Next Report**.
- **Create Offline Bundle…** puts the docker CLI, the scanners and their databases, Kubernetes, cosign and the helper images in one zip with a manifest and checksums. **Install from Offline Bundle…** checks every file before it writes anything, and scans then use the bundle's databases. `quayside bundle` does both from a terminal.
- `tools.mirror` sends Quayside's own downloads to an internal mirror, still checked against their checksums.
- **Export Templates…** and `quayside policy templates` write Group Policy's ADMX and ADML, a macOS profile, a Linux policy file and the MSI's properties for every key, and the MSI now takes them: `msiexec /i Quayside.msi QUAYSIDE_UPDATES_CHANNEL=stable`.

### Templates

- A Templates page launches the services an app talks to while you build it: PostgreSQL, MySQL, MariaDB, SQL Server, MongoDB, Valkey, RabbitMQ, Kafka, NATS, Mailpit, RustFS, Keycloak, Azurite, LocalStack, the Cosmos DB, Service Bus and Event Hubs emulators, the Aspire dashboard, Jaeger and Grafana's OTEL-LGTM, plus PostgreSQL with pgAdmin and Kafka with a UI as apps. Each image is pinned to a digest, and nothing downloads until you launch it. See [Templates](https://ievangelist.github.io/quayside/docs/templates). ([c21c1af7](https://github.com/IEvangelist/quayside/commit/c21c1af7))
- **Launch…** picks a free name and free ports, makes the passwords and keeps them in your system's credential store, keeps data in a volume, and shows each step as it downloads, starts and waits until the service is ready. Launching the same template again gives it its own name, ports and volume.
- Ports open on this computer only. **Reachable from other devices** opens them to your network, and says when the service has no password.
- When a launch is ready, its connection strings hide their passwords until you ask, **Copy** copies them in full, and a service with a web page has **Open in Browser**.
- SQL Server and the Service Bus and Event Hubs emulators show their license, and **Launch** waits until you accept it.
- The command palette has **Launch** followed by each template's name.
- Agents can list templates and launch one through the MCP server's `templates` toolset. Quayside asks first, and agents see connection strings with the passwords masked.

### Containerize a folder

- A new page, **Containerize a Folder…**, reads a project folder and drafts a `Dockerfile`, a `.dockerignore` and a `compose.yaml` with watch rules for it. Open it on the Builds page, in the command palette, or on the Apps page while it has no apps; dropping a folder without a Dockerfile on the Builds page offers it too. It knows Node.js, Python, Go, .NET, Java, Rust, PHP and Ruby projects and their common frameworks, and a folder that holds several projects gets files for each. See [Containerize a folder](https://ievangelist.github.io/quayside/docs/containerize). ([b555c93d](https://github.com/IEvangelist/quayside/commit/b555c93d))
- The page says what Quayside found and which file told it so, such as Express from `package.json` and port 3000 from `bin/www`, and lets you choose the base image and the port. Every Dockerfile it drafts passes Quayside's own checks with no problems or warnings. Dependencies install in their own cached stage and the app runs as a user that isn't root; Node.js, Python, PHP and Ruby servers get a health check too.
- Nothing is written until you choose **Write Files**. A file that's already in the folder is replaced only after you've seen how it changes and ticked it, and nothing is written if a file changed since Quayside read the folder. **Build and Run** then starts the folder as an app on the active engine with Watch on.
- With AI turned on, **Refine with AI** changes the drafts where the project needs something they can't know, such as a health endpoint the app already serves, says why for each change, and shows what Quayside's checks find with the changes made.
- Agents get the same drafts from the MCP server's new `craft` toolset. `propose_container_files` drafts without writing anything, and `write_container_files` writes after you've seen each file and allowed it; **Undo Change** puts back what was there.

### .NET file-based apps and solutions in Containerize a Folder

Containerize a Folder finds more kinds of .NET app ([#99](https://github.com/IEvangelist/quayside/issues/99), [4fbac922](https://github.com/IEvangelist/quayside/commit/4fbac922)).

- A C# file that runs on its own, the kind `dotnet run app.cs` starts, is an app without a project file. Its Dockerfile publishes it for the .NET runtime image, since native AOT, which these files use by default, doesn't build on the SDK image.
- A `.sln` or `.slnx` decides which projects count. When it holds more than one app, such as an API and a worker, **App** lets you choose which one to containerize. Libraries, test projects and projects the solution doesn't list aren't offered.
- The Dockerfile restores every project the app references, including the ones those projects reference, so a restore no longer fails on a project it didn't copy.

### Ports

- A new Ports page, under Networks in the sidebar, lists every port published on your computer by containers, Compose apps, sandboxes and Kubernetes port-forwards. Each port shows what answers there (an HTTP status with the page's title, HTTPS, TCP open, No reply or Closed), what it goes to, the program holding it and the engine. **Problems** finds ports nothing answers behind and ports another program listens on too. See [Ports](https://ievangelist.github.io/quayside/docs/ports). ([05538dd9](https://github.com/IEvangelist/quayside/commit/05538dd9))
- Quayside checks each port once a minute while the page is open, on your computer's loopback address only, and stops when you leave it.
- **Check a Port…**, on the page and in the command palette, says whether a container can publish a port before you try: free, published by a container, in use by a named program, or reserved by Windows, with the next free port.
- On Windows, **Reserved by Windows** lists the ports Windows NAT sets aside, which no program can use even though nothing shows as using them, and shows the commands that free a range. Quayside never runs them. The Run dialog refuses a reserved host port and names the range, warns about a port another program holds, and an app's checks report both before it starts ([docker/desktop-feedback#783](https://github.com/docker/desktop-feedback/issues/783)).
- **Open in Browser** on a container with more than one port asks which to open once and remembers it for that container, and an app's page and graph open the same one ([docker/for-win#9537](https://github.com/docker/for-win/issues/9537)).
- Agents can read the same list, or everything about one port, through the MCP server's new `list_endpoints` tool.

### The quayside command line

- `quayside` checks on Quayside and its containers from a terminal: `quayside status`, `engines`, `engine use`, `ps`, `ports`, `logs` (with `-f`), `open`, `diagnose`, `reset`, `sandbox list|start|stop|exec`, `templates list|launch`, `init`, `update check` and `features list|on|off`. Every command takes `--json` and ends with a documented exit code, so scripts can check the result. See [Command line](https://ievangelist.github.io/quayside/docs/command-line) ([docker/for-win#5458](https://github.com/docker/for-win/issues/5458), [f934a757](https://github.com/IEvangelist/quayside/commit/f934a757)).
- It asks the Quayside that's running, through a pipe or socket only your account can open, and starts Quayside without its window when it isn't running. `--no-launch` fails instead, and `quayside status` never starts it.
- `quayside reset`, `quayside sandbox start`, `quayside templates launch`, `quayside init` and `quayside features on` say what they'll do and ask first, unless given `--yes`. In a script with no terminal to ask in, they do nothing without `--yes`. `quayside init` replaces a file that's already there only with `--overwrite`, and prints how it changes first.
- The setup.exe puts `quayside` on your `PATH`, and uninstalling takes exactly that entry out. **Settings** > **Command line** says what a new terminal runs and adds it where an installer didn't: the MSI, a link in `/usr/local/bin` on macOS, or `~/.local/bin` for the AppImage. The `.deb` and `.rpm` install `/usr/bin/quayside`.
- `quayside completions` sets up Tab completion in bash, zsh, fish and PowerShell, with your containers' and sandboxes' names while Quayside runs.
- The features that had no command now have one. `quayside apps` starts, stops and restarts apps, `container` renames, duplicates, commits and exports containers, and `debug` opens a debug shell in the terminal you're in, in a container with no shell of its own too. `devcontainers` lists dev containers, rebuilds one and opens it in VS Code, `networks` lists networks and creates one with every option **New Network** has, and `remote` tests, adds and removes remote engines. `trace` and `doctor` run Network Doctor, `bake` and `builders` build with Bake and manage builders, `gpus` shows and checks GPUs, and `mirrors` and `proxy` show and test registry mirrors and the proxy. `quayside logs -q` keeps the entries a log query matches. See [Command line](https://ievangelist.github.io/quayside/docs/command-line#commands).
- They ask first where the window does or something gets deleted, replaced or pulled, unless given `--yes`, and `quayside remote` trusts a new host key only once you agree or `--host-key` names its fingerprint. Ctrl+C stops a rebuild, a bake, a trace or an app starting. Tab completion adds the names of your apps, dev containers, builders and remote engines.

### Bake, builders and build caches

- A new Bake page builds every image a `docker-bake.hcl`, `docker-bake.json` or Compose file defines, in one run. Open a Bake file or a folder from **Bake** on the Builds page, or drop one on the page. The targets sit in a graph by what they build on, with a table and the variables beside it; choose a group, every target or single ones, and the page says what the run builds first. See [Bake](https://ievangelist.github.io/quayside/docs/builds#bake). ([aff9f5ac](https://github.com/IEvangelist/quayside/commit/aff9f5ac))
- Each target's steps fill a track on its node as Bake runs, and each target joins the build history as a build of its own, with its steps, its log and a *Bake* tag. When one fails, the page says which and what built before it, and **Bake Again** on a target's build runs just that target.
- **Create Builder…** under **Builders** makes a BuildKit builder: a container on the engine, a remote BuildKit over TCP (with TLS) or SSH, or a Kubernetes deployment. The dialog lists every command before it runs any, then shows each step with its result and time. Over SSH it checks first that a key answers, so nothing asks for a password. Each builder's menu has **Use for Builds**, **Start**, **Stop**, **Inspect…** and **Remove…**.
- The Build dialog's new **Advanced** section builds on another builder and reads or saves a build cache in a folder, a registry or the image itself, with earlier stages' steps too when you tick **Every stage**. An option the engine can't use stays in view, turned off, with the reason.
- **BuildKit history** on the Builds page lists the builds BuildKit recorded, from Quayside, a terminal or an editor. Open one to see what it started from, what it made and where it failed, export it to a `.dockerbuild` file, or remove it from the history. It reads only a builder with BuildKit 0.29 or later, because an older one can stop while its history is read, and on Docker Engine before 29.4 that stops the engine ([moby/moby#52257](https://github.com/moby/moby/issues/52257)).
- Bake, builders, cache options and BuildKit history need Docker Engine. On WSL Containers, Podman and Apple's containers, each says why it isn't there, and Podman reads and saves a registry cache.
- Agents can read a Bake file's targets and bake them through the MCP server's new `bake` toolset. Quayside asks you first.

### Pods, Kubernetes YAML, systemd units and secrets for Podman

While Podman is your engine, the sidebar has **Pods**, with tabs for pods, secrets and systemd units, and a container's **More** menu has Podman's actions. Other engines don't show them, and a link to Pods says why. See [Podman](https://ievangelist.github.io/quayside/docs/podman). ([7fbcc7ee](https://github.com/IEvangelist/quayside/commit/7fbcc7ee))

- Pods list with what runs in each: *Degraded* when some of a pod's containers run and some don't, its ports, and its infra container. A pod's page has its endpoints, shared namespaces, every container, their logs in one list, and the command that made it. Start, stop, restart and remove a pod as one.
- Make a pod from containers you have with **Create Pod…**. It shows each step before anything changes, keeps the originals stopped as `<name>-before-pod` until you remove them, and puts everything back if a step fails.
- **Play Kubernetes YAML…** reads the YAML as you type and lists what Podman would make: pods, containers, host ports, volumes, Secrets and ConfigMaps, the images it pulls, what plays differently, such as a Deployment's replicas, and what Podman leaves out, such as Services. A pod by the same name holds it back until you turn on **Replace pods that already exist**, and a host port another container publishes until you change the YAML. **Generate Kubernetes YAML…** writes a container or pod out as a Pod or Deployment, to copy or save.
- A container can run as a systemd service: **Run as systemd Service…** shows the Quadlet unit Quayside writes for it, then has systemd run it, start it at login or boot, and restart it, with or without Quayside open. The **systemd Units** tab lists the units Quadlet runs, with their services' state, and starts, stops, restarts and removes them. Units go in your user's folder for rootless Podman on Linux, and in the Podman machine on Windows and macOS.
- A secret's value goes to Podman once, on its standard input, from **New Secret…**. Quayside doesn't keep, log or show it again. The Run dialog gives a container secrets as files in `/run/secrets` or as environment variables.
- On rootful Podman on Linux with CRIU, **Checkpoint…** saves a running container's memory to disk and **Restore…** picks up where it left off. Everywhere else they say why not.
- The [Ports](https://ievangelist.github.io/quayside/docs/ports) page shows a pod's ports as the pod's, and on rootless Podman, where the port forwarder answers for a port with nothing behind it, says *Nothing listens inside the container* instead of *TCP open*.
- On Podman on a remote engine, pods, Kubernetes YAML and secrets work as they do here. **Run as systemd Service…** and **Checkpoint…** are off there, with the reason.
- `quayside pods` lists pods from a terminal, and the MCP server's new `podman` toolset lists pods and secrets, starts and stops pods, and writes or plays Kubernetes YAML. Pod actions and playing ask you first, and agents can't make secrets.

### Dev containers

Dev containers from VS Code and the Dev Container CLI now show on the Apps page with your Compose and Kubernetes apps, marked **Dev Container**. See [Dev containers](https://ievangelist.github.io/quayside/docs/dev-containers) ([docker/desktop-feedback#227](https://github.com/docker/desktop-feedback/issues/227), [37f3171f](https://github.com/IEvangelist/quayside/commit/37f3171f)).

- Quayside finds them from the labels the Dev Container CLI puts on their containers, so the ones VS Code made are there without doing anything. **Open Dev Container…** lists a project folder's dev containers before they're built, including folders with more than one configuration, and dropping a `.devcontainer` folder or a devcontainer.json on the page does the same. A dev container on Compose lists once, with all its services.
- **Open in VS Code** opens one in a new VS Code window, built first when its container isn't there yet. **Copy VS Code Command** copies the command to run from a terminal.
- **Rebuild…** says what it's about to do, then runs the Dev Container CLI against the engine you use and shows each step with how long it took: removing the old container, building the image with its features, creating the new one and each lifecycle command. **Build without the cache** builds every layer again. When the CLI isn't installed, the dialog gives the command that installs it. On WSL Containers, Rebuild goes through Quayside's Docker API.
- A dev container's page reads its devcontainer.json for you: its features and their options, its lifecycle commands in the order they run, the ports VS Code forwards, its extensions and who it works as. **Terminal** opens as its remote user in its workspace folder.
- A devcontainer.json with a mistake no longer stops the list. Its page shows the line and column, the lines around it with a caret under the spot, and what's wrong, such as a comma missing at the end of a line. Comments and trailing commas are fine, as in VS Code.
- Stop, Start and Remove act on a dev container's container, or on its whole Compose project. Rebuild, Stop and Remove are credited on the change timeline, and a rebuild's new container continues the same history.
- Agents can list dev containers and rebuild one through the MCP server's new `devcontainers` toolset. Rebuilding always asks you first.

### Debug shells

- A container whose image has no shell, such as a distroless or scratch image, gets a debug shell in its Terminal tab. Toolbox starts BusyBox or netshoot beside the container, in its processes and network, with the container's files at `/target`. Copy In copies BusyBox into the container while the shell is open and removes it afterwards. Each way says which engines can use it, and why it can't when it can't. See [Debug shells](https://ievangelist.github.io/quayside/docs/container-details#debug-shells). ([c39809c1](https://github.com/IEvangelist/quayside/commit/c39809c1))
- An open debug shell shows a DEBUG chip, where the container's files are, and Tools, which lists the commands it brings.
- A running container's row menu has **Debug Shell**, and the command palette has **Open Debug Shell in** followed by the container's name.
- Agents can pass `debug: true` to `exec_in_container` to run a command in a container without a shell, or without the program. Quayside asks first and says which way it will use.
- BusyBox and the toolbox images are pinned to exact versions and checked, and download the first time you open a debug shell.

### Rename, duplicate, commit and export

A container's row menu, the **More** menu on its page and the command palette now rename, duplicate, commit and export containers. See [Containers](https://ievangelist.github.io/quayside/docs/containers#rename). ([5550a4eb](https://github.com/IEvangelist/quayside/commit/5550a4eb))

- **Rename…** gives a container a new name while it keeps running. WSL Containers has no `rename`, so Quayside renames through the engine's own daemon and keeps showing the new name. Apple's containers use their name as their ID, and Rename says it isn't available there.
- **Duplicate…** shows the copy before anything changes: its name, each published port on its address at the next free host port, each named volume shared, copied or empty, and what the copy keeps and leaves out. If a step fails, Quayside removes what it made.
- **Commit to Image…** saves a container's files as an image, with an optional message and author, and pauses the container while it's written. The notification opens the new image.
- **Export Filesystem…** writes a container's files to a `.tar` file you choose, with the bytes written against the container's size in Activity. **Cancel** leaves no file behind.
- Agents can rename a container and commit one to an image through the MCP server's new `containers` toolset. Both ask you first.

### Creating networks

- **Create Network** asks for more than a name: the driver, the subnet, gateway and IP range, IPv6 and its subnet, DNS servers on Podman, Internal only, Attachable and labels. Each field is checked as you type, with a button that fixes what it can, and a driver or option the engine can't do is unavailable with the reason. See [Creating a network](https://ievangelist.github.io/quayside/docs/networks#creating-a-network). ([59833cc7](https://github.com/IEvangelist/quayside/commit/59833cc7))
- **Suggest a Free Subnet** picks the first `/24` that no network on the engine and no route on your computer uses, VPN routes included, and says what it checked. A subnet that overlaps a VPN route gets a warning naming the VPN, because containers on it can't reach anything behind the VPN. **In use here** shows what the dialog checked, on a strip of the private range and in a table.
- On Linux, Docker Engine and Podman running as root make macvlan and IPvlan networks, which put containers on your own network. The parent interface comes filled in, and one button fills in the subnet, gateway and an IP range from that interface's network. Macvlan on Wi-Fi points you to IPvlan, because access points drop traffic from MAC addresses that didn't connect to them.
- Docker Engine in a Swarm makes overlay networks, and **Attachable** lets containers started outside a Swarm service join them.
- Agents can create a bridge network through the MCP server's new `create_network` tool, on a free subnet if they ask for one. Quayside asks you first.

### Save points and backups

- A volume's page has **Save Points**: a copy of the volume on the same engine, taken in seconds and restored in place. **Take Save Point…** stops, pauses or leaves running the containers using it while it copies, and takes a note. **Restore…** names what it replaces and which containers stop, and keeps a save point of what was there so the restore can be undone too. An app's page takes one of every volume the app mounts, restored together. ([10a73873](https://github.com/IEvangelist/quayside/commit/10a73873))
- Quayside takes a save point on its own before **Apply Changes**, an image update or an agent recreates a container that uses a volume, and a notification says so with **Restore…**. It keeps the newest 3 for each volume, skips volumes over 1 GB, stops at 10 GB in all, and never takes one that would leave less than 5% of the engine's disk free. **Settings** > **Save points and volume backups** changes the limits or turns them off.
- **Backups** sends a volume to a folder as a `.tar.zst` archive with a checksum, or to a registry as an OCI artifact, optionally encrypted with an age passphrase kept in your system's credential store. Schedules back a volume up to a folder every hour, day or week and keep the newest few. **Import Backup…** reads one back, or a `.tar` from **Export…**, into a new volume or over this one.
- Agents can list, take and restore save points through the MCP server's `system` toolset. Restoring always asks you first.
- `quayside volumes` lists volumes with their save points from a terminal. `save-point`, `back-up` and `restore` do what the window does, and `restore` says what it replaces and asks unless given `--yes`. See [Volumes](https://ievangelist.github.io/quayside/docs/volumes#from-a-terminal).
- A backup pushed to a registry stops if the registry says to go on uploading at another address, instead of sending your sign-in there.

### Log queries and alert rules

- The Logs tab's search is a query field now. Words still find lines, and the field also takes levels (`level>=warn`), fields (`req.url:/checkout`, `status=500`, `responseTime>500`, `msg~timeout`), `-word` to leave lines out, quoted phrases, `OR` and parentheses, and time ranges such as `@-15m`. It colors the query as you type, suggests the fields your lines have and their common values, and says where a query goes wrong. See [Queries](https://ievangelist.github.io/quayside/docs/container-details#queries). ([0dc9f13c](https://github.com/IEvangelist/quayside/commit/0dc9f13c))
- Queries run in Quayside's backend over every line the tab holds and every new line as it arrives, so the tab keeps following while it filters: about 35 ms for 100,000 lines on a typical PC. The footer says how many lines match and how long the query took.
- **Summary** shows what the query matches: entries over time by level, a field's most common values and a numeric field's percentiles. Choosing a bar, a value or a percentile narrows the query.
- **Saved** keeps queries by name for an app or a container; an app's show in each of its containers' Logs tabs too. Choosing a field's value in an open line adds it to the query, in place of the old filter chips.
- With **Log alert rules** on in **Settings** > **Labs**, **Rules** in the Logs tab watches a container, a whole app, a Podman pod, a dev container or a Kubernetes app for a query: at least so many matching lines in some minutes, or none for some minutes. A rule that fires shows a notification with **View Logs**, adds an insight with the lines that matched and what changed just before, and can call an HTTPS webhook, such as Slack's or Teams'. The editor tries a rule on the lines you have before you save it. See [Alert rules](https://ievangelist.github.io/quayside/docs/container-details#alert-rules).
- A rule on a dev container keeps following it after **Rebuild** makes a new container. A rule on a Kubernetes app follows every container in the app's pods, including the ones a rollout or a restart brings, names the pod that matched when it fires, and says **Can't follow** with kubectl's reason while the cluster can't be reached.
- Agents can search logs with the query language through the MCP server's new `query_logs` tool, and read your alert rules with `get_log_alerts`, in the new `logs` toolset.

### Change timeline

- Apps and containers get a Timeline tab once you turn on **Change timeline** in **Settings** > **Labs**. From then on Quayside records what the engine reports about each container, what Quayside did (Apply Changes with what it recreated and why, image changes with the old and new image IDs, Watch rebuilds and compose file edits) and what agents did through the MCP server, each with who did it. Edits to a compose file made outside Quayside show up too. See [App details](https://ievangelist.github.io/quayside/docs/app-details#timeline). ([ff38ce26](https://github.com/IEvangelist/quayside/commit/ff38ce26))
- A crash or an unhealthy check names the last change anyone made before it, such as "2 min after recreated worker · You", and a container that keeps crashing folds into one row.
- **Logs Around This** opens a container's logs from a minute before an entry to a minute after it. With AI on, **Diagnose From Here** asks the assistant about that moment, and **Diagnose** reads the recent timeline too.
- Agents can read a timeline with `get_timeline`, in the new `timeline` toolset, while the change timeline is on.
- `quayside timeline <app|container>` prints the same timeline in a terminal, newest first, or as JSON with `--json`.
- Each app and container keeps up to 5 MB, for 30 days, in Quayside's data folder, and compose diffs mask environment values. Turning the change timeline off stops recording and offers to delete what it kept.

### GPUs for containers

Quayside finds the GPUs in your computer and says what each engine can give a container: CUDA on an NVIDIA GPU, DirectX 12 on any GPU Windows has a driver for, and `/dev/dri` on Linux. See [GPUs](https://ievangelist.github.io/quayside/docs/gpus). ([6b0b5768](https://github.com/IEvangelist/quayside/commit/6b0b5768))

- The Run dialog has a **GPUs** field: **None**, **All**, or **Choose** where the engine can pass GPUs one at a time, with a sentence on what **All** gives on your engine. Without an NVIDIA GPU, WSL Containers and Docker in WSL give containers DirectX 12 through `/dev/dxg` and WSL's libraries, for apps built for DirectML, Direct3D 12 or Mesa's D3D12 driver.
- **Settings** > **Engines** > **GPUs** lists your GPUs and a row per engine with what its containers get, or the steps it needs first, such as installing NVIDIA's container toolkit, with each command to copy. Apple's containers can't use a GPU, and their row says why.
- **Check GPU** proves it with a container. With an NVIDIA GPU it runs `nvidia-smi` in NVIDIA's CUDA image, which it pulls only after showing its size (35 MB); without one, it looks for DirectX 12 where the engine runs and pulls nothing.
- Containers with GPUs carry a **GPU** chip in the list and a GPUs fact on their page, and their Stats tab charts the GPU's use and memory every 2 seconds while it's open.
- Compose files' `gpus:` and GPU device reservations start services with GPUs on every engine, and an app's checks say before it starts when the engine can't give a service what it asks for. Editing a container keeps its GPUs, which recreating it used to drop.
- When NVIDIA's container toolkit stops a container from starting, Quayside says why in plain words. Agents can read your GPUs with the MCP server's new `get_gpus` tool, and `run_container` can give a container every GPU.

### Docker inside WSL distros

- Turn Docker on in a WSL distro under **Settings** > **WSL distros**, and `docker`, Docker Compose and Testcontainers in it use the engine selected in Quayside, WSL Containers included. Switching engines changes nothing inside the distro. See [Docker inside WSL distros](https://ievangelist.github.io/quayside/docs/wsl-integration). ([2aba17db](https://github.com/IEvangelist/quayside/commit/2aba17db))
- Before it changes anything, Quayside lists each change: a small relay in `~/.quayside`, how it starts (a systemd user unit, or your shell's profile), the `quayside` Docker context, and, if you choose, `DOCKER_HOST` for Testcontainers and `/var/run/docker.sock` for tools that only look there. Turning the distro off undoes exactly those changes and leaves a file you've edited since as it is.
- Folders in the distro mount into containers, as `docker run -v $(pwd):/app` and Compose's volumes expect, on WSL Containers, Docker Desktop and Docker Engine in another distro.
- **Test** checks a distro from the inside, step by step. A relay older than Quayside's, or one that doesn't answer, gets **Update Relay** or **Set Up Again** on its row.
- Requests from a distro go through Quayside's Docker API, so they're in Diagnostics with every other client's. The relay starts Quayside's bridge only while Docker in the distro is in use, and lets it go after a minute without a connection.

### WSL disks and memory

On Windows, the Storage page shows how much WSL takes of your drive and your memory, and gives it back. ([dacc22bc](https://github.com/IEvangelist/quayside/commit/dacc22bc))

- **WSL disks** lists every virtual disk WSL keeps: WSL Containers' session disk, each distro's own disk, the data disks Quayside made and Docker Desktop's. Each shows what it takes on the drive, what's used inside it and about how much compacting frees.
- **Compact…** shows what it frees and everything that stops, with each step's command, before anything changes. Compacting needs administrator rights, so Windows asks first and nothing stops until you approve. **Compact When Idle** waits until the engine runs none of your containers.
- **Make Sparse…** makes an engine's own disk give space back on its own as files are deleted. For your own distros and Docker Desktop's disk, **Shrink It Yourself** lists the commands to run.
- **WSL memory** shows what each WSL VM holds of this PC's memory and how much of that is file cache, and **Reclaim Now** gives the cache back. **Settings** > **WSL memory** sets WSL's memory limit in `.wslconfig` and whether it gives memory back on its own, showing the change as a diff and keeping your comments.
- The AI page says when a disk takes several times what it holds, or when WSL holds far more memory than its containers use. Agents can read the same through the MCP server's `get_wsl_storage` tool, in the new `wsl` toolset, and `quayside storage` prints it in a terminal.

### Parallel stacks

Several branches of one app can run at the same time, each from its own git worktree. Turn on **Parallel stacks** in **Settings** > **Labs**. ([033932ab](https://github.com/IEvangelist/quayside/commit/033932ab))

- A compose file in a linked git worktree runs as a stack of its own, named after its project and branch, such as `shop-feature-cart`, beside the main checkout's `shop`. It gets its own networks and volumes, and a `container_name` in the file gets the branch added.
- Each stack gets host ports of its own between 40000 and 48999 that keep their last two digits where they can, so web's 8080 runs on 43080. A stack keeps its ports every time it starts, no two stacks get the same one, and they open on 127.0.0.1. When another program holds one as the stack starts, only that port moves, and the output says to where.
- Services hear where the others listen through `QUAYSIDE_PORT_<SERVICE>` variables, which the compose file can use too, such as `${QUAYSIDE_PORT_API:-3000}`.
- The Apps page groups a repository's stacks under it, after its main checkout, each with a **WORKTREE** chip, its branch and each port with the one it moved to. A stack's page lists its worktree, repository and ports, and **Copy Compose Command** copies a `docker compose` command that runs the same stack from a terminal.
- A stack whose worktree was deleted reads **Worktree missing**, and **Remove Stack and Its Volumes** deletes everything it made.
- Agents can give `start_app` a path in their worktree to start its stack, and the new `get_stack` tool, in the `stacks` toolset, says where a worktree's stack listens.
- `samples/shop` is a small app to try it with.

### Local models

- A **Models** page lists the model servers on this computer: Ollama, Docker Model Runner, LM Studio, Foundry Local, Podman AI Lab and llama.cpp's server. Each one shows its version, address and OpenAI-style API, and each model its size, context and a GPU lamp with a meter of the memory it needs against your GPU's. Quayside asks only servers on this computer, at 127.0.0.1 and ::1, and only while the page or AI setup is open. ([db95c293](https://github.com/IEvangelist/quayside/commit/db95c293))
- **Test** sends a model one short prompt and shows the reply as it streams, then its tokens a second and how long the first token took. **Use for Quayside AI…** shows what changes in AI setup and then points Quayside's assistant at the model. **Pull a Model…** pulls into Ollama or Docker Model Runner with each layer's progress in Activity, and **Remove…** deletes a model once you confirm.
- A server that answers your whole network without a key gets a warning with the command that binds it to 127.0.0.1. Quayside never changes a server's settings itself.
- Compose files that declare `models:` get them on every engine: from Docker Model Runner where it runs, as `docker compose` does, and otherwise from an Ollama service Quayside adds to the app, with models kept in one volume every app shares. Each service gets the model's address and name in the variables the Compose specification defines, and the app's graph shows its models.
- `quayside models` lists them from a terminal, and agents get `list_models` and `pull_model` in the MCP server's `models` toolset.
- It's in Labs, off until you turn on **Local models** in **Settings** > **Labs**.

### A Flatpak for Linux

Each release now has a Flatpak bundle for x64 and Arm64 Linux, next to the AppImage, `.deb` and `.rpm`. Install it with `flatpak install --user` and the bundle's file name ([#55](https://github.com/IEvangelist/quayside/issues/55), [7ea4d7fa](https://github.com/IEvangelist/quayside/commit/7ea4d7fa)).

- Quayside in the Flatpak runs the `docker`, `podman` and `kubectl` already on your computer, on the host, and reaches the Docker and Podman sockets, so it works with the engine you have.
- A Flatpak bundle can't update itself. Quayside still tells you when a new version is out, and the update dialog has **Download Bundle** and the command that installs it over the copy you have, keeping your settings.
- Settings shows how this copy updates: in the Flatpak, **Install updates** becomes **New versions**, with **Notify Me** and **Manual**.
- **Start Quayside when you sign in** works in the Flatpak: Quayside asks your desktop's Background portal, and your desktop may ask you first. On a desktop without the portal, the switch stays off and says how to add Quayside to your desktop's startup applications instead.

### A shorter sidebar

- Select **Engine** or **Workflows** to fold that group. The page you're on stays showing, and Quayside remembers which groups you folded. ([6b894108](https://github.com/IEvangelist/quayside/commit/6b894108))
- Right-click a page in the sidebar and choose **Hide from Sidebar** to take it out. Hidden pages wait in **More**, at the bottom of the sidebar, along with **Show Hidden Pages** to bring them all back.
- When the window is too short for every page, the ones that don't fit move into **More** instead of the sidebar scrolling.
- Extensions, AI, Diagnostics, Settings and **Collapse Sidebar** share one row of icons at the bottom.

### Labs and managed settings

- A new Labs section in Settings holds features that change your system, need administrator rights, open a listener or run in the background, each off until you turn it on. The first time you turn one on, a card says what it changes, with Cancel focused, and the command palette offers Turn On and Turn Off for each. See [Labs](https://ievangelist.github.io/quayside/docs/labs). ([32730421](https://github.com/IEvangelist/quayside/commit/32730421))
- Organizations can preset or lock Quayside's settings, turn Labs features on or off or hide them, lock the update channel and how updates install, set the proxy and add certificates Quayside and its tools trust, limit the AI providers people can pick, and turn the MCP server on or off. Quayside reads the policy from `HKLM\SOFTWARE\Policies\Quayside` and `HKCU\SOFTWARE\Policies\Quayside` (Group Policy or Intune), a macOS configuration profile, or `/etc/quayside/policy.json`. A locked setting shows a lock, and Reset leaves it alone. Settings > About lists the whole policy under View Policy with secrets masked, and Diagnostics names any key Quayside skipped. See [Managed settings](https://ievangelist.github.io/quayside/docs/managed-settings).
- Test runs can start Quayside with Labs features on through `QUAYSIDE_FEATURES` (`all`, or a list of ids). Diagnostics says when it's set.

### Local domains with HTTPS (Labs)

Containers open at names such as `web.shop.localhost` as well as at port numbers, over HTTPS without a certificate warning. It's in **Settings** > **Labs**, off until you turn it on. ([5c5141f7](https://github.com/IEvangelist/quayside/commit/5c5141f7))

- Every running container that publishes a web port gets a name: `<service>.<app>.localhost` for a service of a Compose app and `<container>.localhost` for any container. A `dev.quayside.domain` label adds names of your own under its app's name or its container's, such as `docs.localhost`, or `*.docs.localhost` for every name under one. A label can't take a name Quayside gives another container, or one under another app's name, and a label set in an image counts for nothing, so a container you pull can't take your app's name and the sign-ins your browser keeps for it.
- Quayside listens on ports 80 and 443 of `127.0.0.1` and `::1` only, and passes each request to the container's published port with WebSockets, HTTP/2 and gRPC intact. When another program holds a port, it takes 8080 or 8443 and names the program.
- It makes a certificate authority that can sign only names under `.localhost`, keeps its key in the credential store, and signs each name's certificate when a browser first asks. **Trust…** lists what changes before your system asks: your account's trusted roots on Windows, your login keychain on macOS, and the commands to run on Linux. **Remove…** takes it out again.
- **Settings** > **Local domains** walks through setup as a checklist, with **Check** to open a name through Quayside, and shows every name and what it opens. The Ports page gets a **Name** column, Open in Browser and app graphs open containers at their names, and **Show Hosts Lines…** gives the hosts-file lines for programs that don't find `.localhost` names.
- `quayside domains` lists the names in a terminal, and agents read them with the MCP server's `list_local_domains` tool, in the new `domains` toolset.

### Resource saver (Labs)

- Resource saver stops the engine in use after it sits idle, 10 minutes unless you pick another time in **Settings** > **Resource saver**, and starts it again when something needs it: an action in Quayside, a Docker client, an agent or a `quayside` command. Turn it on in **Settings** > **Labs**. ([b6fd7198](https://github.com/IEvangelist/quayside/commit/b6fd7198))
- Docker Engine in a WSL distro rests by stopping the distro, but only when nothing else runs in it, such as a terminal. A Podman machine and Apple's container services stop, and WSL Containers stops its session on its own once Quayside lets go of it. Docker Desktop, Docker Engine and Podman on Linux, and remote engines don't rest.
- While the engine rests, the status bar shows a moon and a banner says when it stopped and how much memory that freed, with **Wake Now**. Pages keep what they showed and don't wake the engine. A toast names what woke it and how long waking took, and Diagnostics keeps the last ten wakes.
- A Docker client's request waits up to 30 seconds while the engine wakes, then fails with a message that says why it didn't. `quayside engine rest` and `quayside engine wake`, and the MCP server's `get_resource_saver` and `rest_engine` tools in the new `saver` toolset, rest and check it from a terminal or an agent.

### Languages (Labs)

- **Settings** > **Appearance** > **Language** sets the window's language: **System**, which follows your OS when Quayside has its language, or **English**. ([d773f91f](https://github.com/IEvangelist/quayside/commit/d773f91f))
- With **Preview languages** on in **Settings** > **Labs**, the list adds machine-translated Deutsch, Español, Français, 日本語, Português (Brasil) and 中文（简体）, each with how much of Quayside it covers so far. Picking one changes the window at once, without a restart, and dates, numbers and the labels built into controls follow it. Until the first machine translation arrives, their text is still English.
- The **Pseudo-locale**, listed with them, shows Quayside's text accented and about a third longer, in brackets, so you can see where a translation would be cut off.
- An organization's policy can set the language with the `language` setting.

### USB devices (Labs)

With **USB devices** on in **Settings** > **Labs**, containers can have this computer's USB and serial devices, such as a microcontroller's serial port. ([4805a136](https://github.com/IEvangelist/quayside/commit/4805a136))

- A new **Devices** page lists each USB device with a lamp for where it is: **Not shared**, **Shared**, **Attached to WSL** or **In use by** the containers that have it, with its paths for containers, such as `/dev/ttyUSB0`, and a button that copies its `--device` flag.
- On Windows, usbipd-win hands a device to WSL, where Docker Engine and Podman give it to containers. Without usbipd-win, the page says what installing it changes and installs it with winget, or downloads its installer from GitHub and checks its SHA-256. **Share…** says what sharing changes and what Windows loses, such as a keyboard, before Windows asks for administrator rights once. **Attach** and **Detach** need no administrator rights, and **Attach automatically** keeps a device attached while Quayside runs.
- On Linux, containers have the devices as they are, and on a Mac the page says why containers there can't have any. WSL Containers can't pass devices into containers, and the page and the Run dialog say so.
- The Run dialog has a **Devices** field, with the devices Quayside found a press away. Editing a container keeps its devices, which it used to drop.
- Resource saver doesn't rest a WSL distro or Podman machine with a device attached, since resting would detach it, and says so.
- The page reads usbipd-win every 3 seconds only while it shows, and looks inside WSL only when what's attached changes. Agents list, attach and detach devices with the MCP server's new `devices` toolset, `run_container` takes `devices`, and `quayside devices` does the same in a terminal.

### microVM sandboxes on Windows (Labs)

With **microVM sandboxes** on in **Settings** > **Labs**, a sandbox on Windows can run in a small virtual machine of its own instead of a container, so WSL Containers and Docker Desktop get sandboxes too. ([ae8efafc](https://github.com/IEvangelist/quayside/commit/ae8efafc))

- **New Sandbox** offers **OpenVMM microVM** as the kernel, with its CPUs, memory and disk. It runs Microsoft's OpenVMM on Windows Hypervisor Platform with NVX's Linux kernel and Ubuntu userland, keeps its files on a disk of its own that takes only what's written to it, and boots in a second or two.
- The Sandboxes page shows what microVMs need: Windows Hypervisor Platform, which **Turn On…** turns on after saying it takes administrator rights and a restart, and a one-time download of about 69 MB from GitHub, each file checked against the SHA-256 Quayside pins.
- The review, presets, keys, ports, the flight recorder, requests for unlisted hosts, snapshots, **Hand to Agent**, the MCP tools and `quayside sandbox new --microvm` all work with a microVM. Its listed hosts go through a proxy in Quayside on 127.0.0.1, and with the network off it has no network device at all.
- Each release attaches the source of the Linux kernel and Alpine initramfs the runtime runs, with the runtime's notices.

### Linux machines (Labs)

With **Linux machines** on in **Settings** > **Labs**, a **Machines** page lists the WSL distros, Lima instances, Apple container machines and Podman machines on your computer, and makes, copies and snapshots them. ([d58cc8b4](https://github.com/IEvangelist/quayside/commit/d58cc8b4))

- **New Machine** makes a WSL distro from Ubuntu 24.04, Debian 13, Fedora 45 or Alpine 3.25, with a user that has sudo. Each file is pinned to its SHA-256 in Quayside and checked before `wsl --import` reads it, then again as WSL reads it, so a file swapped after the check isn't imported; a mismatch stops with both hashes. Before anything changes, it lists every step with the command it runs. On macOS and Linux it makes Lima instances from Lima's templates, and on a Mac with macOS 26, Apple container machines.
- Each step shows how long it took, and the download its speed and time left. A run keeps going in Activity with Cancel when you close the dialog, and a failed or cancelled one removes what it made.
- Snapshots of WSL distros are compressed with zstd as they're exported, with a note, and restore as a new distro or in place, after a snapshot of what's there that goes back if the restore fails. Quayside keeps each snapshot's SHA-256 and checks it before restoring, so a snapshot whose file changed since isn't restored. Each machine keeps the newest five unless you choose otherwise. Lima's own snapshots show and restore on the same tab.
- Start, Stop, a terminal, the distro's files, Make Default, Duplicate and Delete, which names the disk it removes. Distros that Docker Desktop, Podman or Quayside's Kubernetes cluster run are listed with whose they are, and a distro that Resource saver rested shows as resting until Start wakes it.
- The page reads the list every 15 seconds while it shows and never in the background. Agents get `list_machines` and `machine_action` in the MCP server's new `machines` toolset, and `quayside machines` lists, starts, stops and snapshots them in a terminal. Quayside asks about each of an agent's actions on its own, so allowing Start for the session doesn't cover Stop or a snapshot. An agent's snapshot pushes out only older ones agents took, never yours, and when it would delete one, the prompt names it and asks every time.

### Windows containers (Labs)

With **Windows containers** on in **Settings** > **Labs**, Quayside runs Windows containers on Windows beside your Linux engine, with Docker's own Windows engine. Both keep running, and the engine switcher moves between them. ([8a9e6556](https://github.com/IEvangelist/quayside/commit/8a9e6556))

- **Set Up…** on Windows Containers' card in the engine switcher opens a page that checks this PC, step by step: the Windows edition, Windows' Containers feature, Hyper-V, the engine and its service. Before anything happens it lists what Set Up changes, marking what needs an administrator or a restart, and Windows asks for administrator approval once for all of it.
- Set Up downloads Docker 29.10.2 for Windows from download.docker.com and checks it against its pinned SHA-256, copies it into Program Files, where only administrators can change it, and registers it as a service on its own pipe, `\\.\pipe\quayside_windows_engine`. It never takes Docker Desktop's `docker_engine` pipe. The service starts only when Quayside needs it, and your account can start it afterwards without an administrator.
- Images has a **Runs Here** column, and Explore says for each tag and each manifest platform whether a Windows image's build runs on this PC with process isolation, needs Hyper-V or won't run. The Run dialog has **Isolation**, says when an image needs Hyper-V, and takes container paths such as `C:\data`.
- What Windows containers can't do, such as BuildKit's build features, pausing, the debug shell and registry mirrors, is turned off with the reason. Resource saver rests them by stopping the service, and energy estimates count the engine and each container's processes.
- Agents can check setup and whether an image runs here with the MCP server's new `windows` toolset, and `quayside engine use windows` switches to them from a terminal.

### Quayside extensions (Labs)

With **Quayside extensions** on in **Settings** > **Labs**, Quayside runs extensions built for it, beside Docker Desktop's. ([0d45796f](https://github.com/IEvangelist/quayside/commit/0d45796f))

- An extension is a folder with `quayside-extension.json` and a web page. It can add pages to the sidebar, tabs to every container's, image's and app's page, commands to the command palette and tools for agents.
- **Install from Folder…** installs one in dev mode: Quayside reads the manifest again each time it changes, reloads the extension's pages when its files change, and lists mistakes in the manifest with where each one is. An image labeled `dev.quayside.extension` installs from **Install from an image**, and an image of a Docker Desktop extension still installs as one.
- Before anything is kept, a review shows each permission in words, who signed the image, checked with cosign, what its backend runs and what it adds. An update that asks for more waits for **Review Update**, with what's new marked. When your organization's policy limits registries or requires signed images, extension images are held to it too.
- Each extension's pages run on an address of their own, `http://<id>.localhost`, served on 127.0.0.1 and [::1] only. Every call its page makes is checked against the address it came from and the permissions it was given, and recorded in the call log with secrets masked. `network:fetch` reaches only the hosts it names, through Quayside's proxy and certificate settings, after redirects too.
- An extension's tools are a toolset of their own for agents, named after its id and listed while it's installed and on. Tools that change something ask first, and an extension whose tools would take more than 10,000 bytes of an agent's context is refused.
- `@quayside/extension-sdk` types the API and has a mock for tests, and `samples/extension-hello` is an extension to start from. `quayside extensions` lists, installs, turns on and off and removes them from a terminal.

### Energy estimates (Labs)

With **Energy estimates** on in **Settings** > **Labs**, Quayside estimates the power your engines and containers use. ([d12fad75](https://github.com/IEvangelist/quayside/commit/d12fad75))

- A container's Stats tab charts what its CPU time costs in watts beside what its engine's processes draw, such as WSL Containers' VM, and on battery the share of the battery it takes in an hour at that rate. Every figure says it's an estimate unless the computer measured it.
- Estimates come from CPU time and a model of a 28 W laptop or 65 W desktop processor, along the load curve Teads measured. Where the computer measures power without administrator rights, Quayside uses it: the battery's discharge on Windows, macOS's own count of each engine VM's energy, and the processor's energy counter (RAPL) on Linux when your user can read it.
- On battery, the status bar names an engine that keeps a CPU busy with no container running, and its popover lists what each engine's processes draw. On Windows and macOS, an insight on the AI page says the same and recommends Resource saver for the engine in use, or stopping another engine.
- Quayside reads every 10 seconds only on battery or while a Stats tab is open, adds no calls to the engine, and keeps the last hour in memory. While it's off, nothing is read.
- Agents can read the same figures with `get_energy` in the MCP server's new `energy` toolset, and `quayside energy` prints them in a terminal.

### Security

- On Windows, the folders Quayside makes in a data folder you choose in **Storage**, such as `D:\Containers`, let in only you, SYSTEM and administrators. They used to take the drive's permissions, which on a second drive usually let any account on the computer change what's in them, such as the programs Quayside runs. Folders made before change the next time Quayside starts; the folder you chose keeps its own permissions. On macOS and Linux they're readable only by you. ([87cd172d](https://github.com/IEvangelist/quayside/commit/87cd172d))
- Programs Quayside downloads into its `tools` and `ai` folders, such as the Docker CLI, the scanners and the AI runtime, are checked against the SHA-256 Quayside recorded when it downloaded them whenever another account could have changed them: the first time each runs after Quayside starts, when Quayside can't close the folder up, as on an exFAT drive or a network share, and once, in the background, when it closes up a folder that was open. One that changed is deleted rather than run, and its download shows again. In a folder only you, SYSTEM and administrators can change, nothing is checked and nothing slows down. ([87cd172d](https://github.com/IEvangelist/quayside/commit/87cd172d))

### Other fixes

- Lists read themselves again when you come back to Quayside from another window, so an image you pull or load in a terminal shows up without switching pages. The Images, Containers, Apps, Pods, Volumes, Networks and Security pages have a refresh button that says when the list was last read and spins while it reads again, the same as <kbd>F5</kbd>. Both say **Refreshed** when they're done, even when nothing changed; on other pages, <kbd>F5</kbd> shows it in a short notification ([#98](https://github.com/IEvangelist/quayside/issues/98), [825c69d6](https://github.com/IEvangelist/quayside/commit/825c69d6)).
- On Windows, when Quayside can't take `\\.\pipe\docker_engine` or `\\.\pipe\quayside-docker`, it asks Windows who holds the pipe instead of assuming Docker Desktop or Podman. When it's another account on the computer or a sandboxed program, **Settings** > **Docker API** and an insight warn that Docker tools reach that program, and Quayside serves its own endpoint on a pipe name nobody else can guess, which the `quayside` context and WSL distros follow. ([8e3b4049](https://github.com/IEvangelist/quayside/commit/8e3b4049))
- On Windows, `quayside` and `quayside mcp` no longer talk to a pipe that a sandboxed program running as you made under Quayside's name while Quayside wasn't running. They already refused one owned by another account. ([1275734e](https://github.com/IEvangelist/quayside/commit/1275734e))
- The call log masks a password in the arguments of `quayside sandbox exec`, such as `--password` or MySQL's `-p`. ([1275734e](https://github.com/IEvangelist/quayside/commit/1275734e))
- Docker API clients that create a network with an IPv4 and an IPv6 subnet on Apple's containers get both. Only the first was used, and a gateway or IP range Apple doesn't take was dropped without a word; the reply now warns about it. ([59833cc7](https://github.com/IEvangelist/quayside/commit/59833cc7))
- Browsing, copying or backing up a volume no longer tries to pull `busybox:latest` when the engine only has an untagged `busybox`. Quayside uses a helper image it can run by name, or pulls `busybox:1.37`. ([5550a4eb](https://github.com/IEvangelist/quayside/commit/5550a4eb))
- Voice control can press **Read Answer** on an insight by saying it: the button's accessible name now starts with the words it shows. ([59be77df](https://github.com/IEvangelist/quayside/commit/59be77df))
- Typing quickly in a list's filter, on Containers, Images, Volumes, Networks or any other list, no longer drops letters. The filter is still kept in the page's address, so Back and links bring it back. ([28bfd12d](https://github.com/IEvangelist/quayside/commit/28bfd12d))
- The Containers list's CPU and Memory columns update with each reading, and a container's insight mark appears beside its name as soon as the insight is found. Both used to keep what they showed when the page opened, often no readings at all. ([28fe32f1](https://github.com/IEvangelist/quayside/commit/28fe32f1))
- The Builds list counts a running build's time up each second again. It used to stop at the time the page opened until the build's next step. ([891940ea](https://github.com/IEvangelist/quayside/commit/891940ea))
- The selection checkboxes on the Containers, Images and Resources tables sit centered in their header and row cells. The header checkbox used to ride high against the top edge of the table. ([eb5c6447](https://github.com/IEvangelist/quayside/commit/eb5c6447))
- On Windows, a damaged program, such as a scanner download cut short, no longer stops Quayside behind an "Unsupported 16-Bit Application" dialog. Quayside reports that the program can't start, and the engine commands waiting behind it go on. ([329083fc](https://github.com/IEvangelist/quayside/commit/329083fc))
- On Windows, pulls, pushes and builds show their progress from the start. On some Windows 11 builds, nothing showed for their first 3 seconds. ([c39809c1](https://github.com/IEvangelist/quayside/commit/c39809c1))
- The Terminal tab no longer prints Docker Desktop's "What's next" suggestions after a command fails. ([c39809c1](https://github.com/IEvangelist/quayside/commit/c39809c1))
- Reading an image's layers from the engine no longer fails now and then with an error from `docker save` after the whole image was read. Quayside left the archive's last closing block unread, and the engine could fail writing it. ([bffc40c1](https://github.com/IEvangelist/quayside/commit/bffc40c1))
- Quayside no longer opens a compose file on a network share (`\\host\share`) that only a container's labels name, such as one an image's labels or a remote engine's host set. On Windows, opening one made Windows sign in to that host with your credentials. A compose file you open yourself still opens from anywhere. ([4547c4bc](https://github.com/IEvangelist/quayside/commit/4547c4bc))
- A search in Settings that matches a word in a section's note, such as Labs' or Network's, marks the word inside its sentence. The rest of the note used to split around it. ([2aba17db](https://github.com/IEvangelist/quayside/commit/2aba17db))
- On Windows, `docker run -i` and `docker exec -i` through Quayside's pipes pass the end of their input on to the container, as Docker's own pipe does, so a command reading a file or another program's output finishes. It used to wait for more input forever. ([2aba17db](https://github.com/IEvangelist/quayside/commit/2aba17db))
- A row of tabs that doesn't fit, as at 200% text or in a narrow window, scrolls sideways. The last tabs used to run under the buttons beside them, such as **Focus on This Panel**. ([26fb2cb0](https://github.com/IEvangelist/quayside/commit/26fb2cb0))
- On Linux, a D-Bus message with a header field Quayside's D-Bus library didn't know could stop notifications, links and the single-window handoff from working. The library is updated to zbus 5.19.1, which fixes it ([RUSTSEC-2026-0724](https://rustsec.org/advisories/RUSTSEC-2026-0724), [6eb4b90a](https://github.com/IEvangelist/quayside/commit/6eb4b90a)).
- On WSL Containers, a Logs tab picks the logs back up when its stopped container starts again. WSL Containers refuses `--tail 0`, so the tab used to keep retrying. ([0dc9f13c](https://github.com/IEvangelist/quayside/commit/0dc9f13c))
- **Add a Remote Engine** keeps its title and buttons in view and scrolls the form between them, as **View Policy** does. Once the host key check and the test results showed, the dialog used to scroll away its title and buttons, most of all in a small window ([#102](https://github.com/IEvangelist/quayside/issues/102), [f8a83944](https://github.com/IEvangelist/quayside/commit/f8a83944)).
- On Podman, an image with more than one tag lists each of its tags on the Images page, as it does on Docker. It used to show its first tag once for every tag it had. ([bf3b49e9](https://github.com/IEvangelist/quayside/commit/bf3b49e9))
- A link to a Settings section, such as **Settings > Registries** from another page, lands on that section when the sections above it finish loading after the page scrolled. On a busy computer it used to stop short, partway through **About**. ([803b4fa7](https://github.com/IEvangelist/quayside/commit/803b4fa7))
- **Trust and Test Again** in **Add a Remote Engine** always tests again. Pressed while the first test was still finishing, it trusted the host key and then did nothing more. ([beee92c9](https://github.com/IEvangelist/quayside/commit/beee92c9))
- A table column dragged wider than its table scrolls the table sideways. The table used to grow past the window's edge, out of reach. ([70b78f62](https://github.com/IEvangelist/quayside/commit/70b78f62))
- A sandbox's network allowlist lets a connection through only by a listed name, or by an address written in a listed range. Its gateway used to accept a bare address whose reverse DNS name was on the list, and a host name with any of its addresses in a listed range, which whoever controls that name or address can arrange. ([ccec3980](https://github.com/IEvangelist/quayside/commit/ccec3980))
- On Windows, Quayside no longer opens a network share named in a project's `.git` file or in a devcontainer.json path. Opening one makes Windows sign in to that host with your account. ([61f78b51](https://github.com/IEvangelist/quayside/commit/61f78b51))
- On Linux, uninstalling the `.deb` or `.rpm` no longer leaves `quayside://` links going to a program that's gone. The packages register links in the desktop file they install, and the first start of this version removes the handler earlier versions wrote in `~/.local/share/applications` and `~/.config/mimeapps.list`. The AppImage still registers itself, and [Install](https://ievangelist.github.io/quayside/docs/install#remove-your-settings-and-data) shows how to remove what it writes. ([7d874213](https://github.com/IEvangelist/quayside/commit/7d874213))
- Agents can't play Kubernetes YAML that reaches past its pods: `play_kube` refuses `hostPath` volumes, `privileged`, `allowPrivilegeEscalation`, the host's network, processes and shared memory, added capabilities and host ports off 127.0.0.1, as `run_container` does, and checks every image the YAML names against your organization's registry list. **Play Kubernetes YAML…** in the window still plays them and lists each one first. ([b10e762f](https://github.com/IEvangelist/quayside/commit/b10e762f))
- An agent's `start_app` lists each service that runs privileged, uses the host's network, adds capabilities or devices, or mounts a folder outside the app, and `rebuild_dev_container` shows an `initializeCommand`, which runs on this computer. Either asks every time, even under **Allow Changes**. ([b10e762f](https://github.com/IEvangelist/quayside/commit/b10e762f))
- Offline bundles are checked against what this Quayside pins: the scanners are pinned releases (Trivy 0.77.0, Grype 0.124.0) as the other tools are, and each image must be the one its manifest records, under its own name. An image under a name Quayside runs itself, such as `busybox:1.37`, must be the one Quayside pins, and after loading Quayside checks what the engine loaded. Bundles can be signed, and `bundles.publicKey` names the key a managed computer accepts them from ([Signed offline bundles](https://ievangelist.github.io/quayside/docs/managed-settings#signed-offline-bundles), [b10e762f](https://github.com/IEvangelist/quayside/commit/b10e762f)).
- **Trust** shows a signer only once cosign verifies the signature for that identity. A signature whose claimed signer doesn't check out reads *Signed (signer not verified)*, in the window and in `get_image_update`. It used to show the identity a signature's certificate claimed, which anyone who can push could set. ([b10e762f](https://github.com/IEvangelist/quayside/commit/b10e762f))
- Docker API requests are read the way the engine reads them: a path that names something else once an encoded `/` in it is decoded, a `\` in a path, a repeated parameter, a `;` or a form body is refused when your organization's policy limits registries or requires signatures, and so is a classic build whose Dockerfile Quayside can't read. Restarts, Podman's own routes, pod starts and `kube play` are checked too. Inside Quayside, **Restart**, Podman pods, sandboxes and **Play Kubernetes YAML** check registries and signatures before anything starts. ([b10e762f](https://github.com/IEvangelist/quayside/commit/b10e762f))

### Other changes

- Hover hints across the app and the docs site are Quayside's own tooltips instead of the browser's: they match the theme, keep inside the window by flipping and shifting near its edges, show line breaks, and appear on keyboard focus too. Esc, a click or scrolling closes one. ([9b4ce274](https://github.com/IEvangelist/quayside/commit/9b4ce274))
- Links from the docs that open Quayside work in copies the installer didn't register them for, such as a development build or one installed before 0.11.1: Quayside registers `quayside://` itself each time it starts, when another copy has it or nothing does. ([1d83d5d9](https://github.com/IEvangelist/quayside/commit/1d83d5d9))
- Each release's SBOMs list what the WSL relay links on Linux under the relay: musl, at the version the relay's build linked, and the `libc` crate. ([7d874213](https://github.com/IEvangelist/quayside/commit/7d874213))
- Quayside keeps its settings and data in `.quayside` in your user folder. The first launch moves them from the app's old settings folder (`%APPDATA%\dev.quayside.app` on Windows). Set `QUAYSIDE_HOME` to keep them somewhere else. Quayside's own Kubernetes cluster stays where it is. ([64a0d1a3](https://github.com/IEvangelist/quayside/commit/64a0d1a3))
- The official [MCP Registry](https://registry.modelcontextprotocol.io) lists Quayside's MCP server as `io.github.IEvangelist/quayside`, starting with this release, so MCP clients and catalogs that read the registry can find it. The listing links to the [MCP server docs](https://ievangelist.github.io/quayside/docs/mcp-server), which show how to turn the server on and add it to your agent. ([#69](https://github.com/IEvangelist/quayside/issues/69), [c61420dc](https://github.com/IEvangelist/quayside/commit/c61420dc))
- [Install](https://ievangelist.github.io/quayside/docs/install#remove-your-settings-and-data) lists what uninstalling leaves on Windows, macOS and Linux, with a command for each that removes it. The setup.exe's **Delete the application data** removes Quayside's logs and what its window stored, and keeps your settings in `.quayside`. Every release's installers are now installed, upgraded from the release before and uninstalled on GitHub's runners. ([#53](https://github.com/IEvangelist/quayside/issues/53), [bf401ae7](https://github.com/IEvangelist/quayside/commit/bf401ae7))

## [0.11.2] - 2026-12-27

Quayside 0.11.2 keeps the window responsive while it downloads tools and while it reads from a slow disk. It also stops AI keys from hanging on Linux, and the docs gain diagrams you can enlarge and share. A new post, [Scanning images with Trivy, Grype and Syft](https://ievangelist.github.io/quayside/blog/scanning-images-with-trivy-grype-and-syft), walks through the Security page.

### Responsiveness

- Quayside stays responsive while it downloads Trivy, Grype, Syft, Dive, Dredge or the docker CLI. Checking and unpacking a download no longer holds up the rest of the app, the Security page asks each scanner its version once instead of every two seconds, and removing a scanner updates the list at once. ([8939739](https://github.com/IEvangelist/quayside/commit/8939739))
- Quick actions across the app, such as reading a saved scan report or a build log, run off the window's own thread, so a slow disk can't freeze the window while they finish. ([8939739](https://github.com/IEvangelist/quayside/commit/8939739))

### Docs

- Click any diagram in the docs, or press **Enlarge** under it, to see it in a larger view. **Share** downloads it as an SVG or PNG in the theme you're reading in, copies it as an image, or copies a link straight to it. ([c54e99e](https://github.com/IEvangelist/quayside/commit/c54e99e))
- Eight more docs pages have a diagram: how a cloud network's gateway reaches the cloud, the path from an Aspire AppHost to a deployment, how an extension's UI reaches its backend, how Trivy, Grype and Syft turn an image into one report, how Kubernetes workloads are grouped into apps, what happens when an app starts, the steps of a network trace, and the services Quayside contacts. ([be3b606](https://github.com/IEvangelist/quayside/commit/be3b606))
- The Security docs, the README and the website name all three of Trivy, Grype and Syft together. ([be3b606](https://github.com/IEvangelist/quayside/commit/be3b606))
- The README and the Install page no longer say Quayside installs with WinGet. It was never published there; download the installer from the latest release. ([c63a31a](https://github.com/IEvangelist/quayside/commit/c63a31a))
- The website uses Google Analytics to count visits, except in browsers that send Do Not Track or Global Privacy Control. The app still sends nothing; the Privacy page lists what the website collects. ([1a757e1](https://github.com/IEvangelist/quayside/commit/1a757e1))
- Blog posts have comments and reactions at the end. Sign in with GitHub to join in; each post's thread is a GitHub Discussion in the Quayside repo. ([61baef6](https://github.com/IEvangelist/quayside/commit/61baef6))

### Other fixes

- On Linux, saving or reading an AI key or token now fails with an error after 5 seconds when the Secret Service doesn't answer, instead of waiting forever. Keys saved by earlier versions still load. ([#94](https://github.com/IEvangelist/quayside/pull/94))

## [0.11.1] - 2026-12-26

Quayside 0.11.1 fixes layouts that broke on long names and in small windows, starting with Settings, where a long engine version ran over the About card's help links. Paths through the app in the docs also open Quayside on the page they name.

### Layout fixes

- In **Settings > About**, a long engine version, such as Docker Engine in Colima, wraps inside the System column instead of running under **Get help**. ([#93](https://github.com/IEvangelist/quayside/issues/93))
- Settings keeps its section list beside the content at every window size Quayside supports, and the list scrolls on its own when the window is short. Before, it moved above the content in small windows and scrolled away. ([#93](https://github.com/IEvangelist/quayside/issues/93))
- A long setting no longer makes every row in its card wider than the card at the smallest window size. ([#93](https://github.com/IEvangelist/quayside/issues/93))
- The suggestions under the image picker in **Compare With** widen to fit a long image name instead of letting it run out of the list. ([#93](https://github.com/IEvangelist/quayside/issues/93))
- A long image tag wraps inside its chip on the Images page instead of losing its end, and the Containers page shows a long container name in full on hover. ([#93](https://github.com/IEvangelist/quayside/issues/93))
- Long lines in the sandbox hand-off snippet scroll with the rest of the code. ([#93](https://github.com/IEvangelist/quayside/issues/93))

### Links from the docs into the app

- Paths through the app in the docs, such as **Extensions** > **Marketplace** or **Settings** > **Docker API**, are links that open Quayside on that page. If Quayside isn't installed, the link offers the download instead. ([720e153](https://github.com/IEvangelist/quayside/commit/720e153))

## [0.11.0] - 2026-12-26

Quayside 0.11.0 gives each image one report from every scanner you have. With Trivy and Grype both installed, a scan runs both and joins what they find, so you see the findings either one would have missed and where they disagree on severity.

### Security

- With Trivy and Grype both installed, a scan runs both and joins their findings into one report. A finding both report is one row, rated as severely as either scanner rated it, and a **Found By** column shows which scanners found it and how each rated it when they disagree. ([65b03fb](https://github.com/IEvangelist/quayside/commit/65b03fb))
- **Scan with** has a new **All** choice, now the default. Pick Trivy or Grype there to scan with just one. ([65b03fb](https://github.com/IEvangelist/quayside/commit/65b03fb))
- If one scanner fails, the report keeps what the other found and names the scanner that failed. ([65b03fb](https://github.com/IEvangelist/quayside/commit/65b03fb))
- The `scan_image` tool for agents uses every installed scanner unless the agent names one. ([65b03fb](https://github.com/IEvangelist/quayside/commit/65b03fb))

### Other fixes

- Quayside loads 52 KB less JavaScript before its first screen by leaving out React Aria's built-in text for languages other than English, which the English-only UI never showed. ([ce56992](https://github.com/IEvangelist/quayside/commit/ce56992))

## [0.10.0] - 2026-12-26

Quayside 0.10.0 leaves more of your agent's context for your containers. Agents connected to Quayside's MCP server start with a short list of core tools and load the rest when a task needs them. Podman also gets its new logo, and every engine's logo sits in the same tile.

### Agents

- Agents start with Quayside's core tools and load the rest in groups as they need them, so Quayside takes about 12 KB of an agent's context on every turn instead of 40 KB. Prompts load the groups they use. For an agent that doesn't refresh its tool list, add `--all-tools` after `mcp` in its configuration. ([fcddb5f](https://github.com/IEvangelist/quayside/commit/fcddb5f))
- Quayside's assistant keeps only the core tools loaded with GitHub Copilot's models and finds the others when it needs them. ([fcddb5f](https://github.com/IEvangelist/quayside/commit/fcddb5f))
- A tool's answer stops at 64 KB instead of 256 KB, and an app's logs give its newest 200 lines unless the agent asks for more. ([fcddb5f](https://github.com/IEvangelist/quayside/commit/fcddb5f))

### Engine logos

- Podman's logo is now its seals-in-a-hexagon mark. On dark themes its outline and colors get lighter so it stays readable. ([a8b23fa](https://github.com/IEvangelist/quayside/commit/a8b23fa))
- The WSL Containers, Docker Engine, Podman and Apple Containers logos share one rounded-square tile, in the app, on the website and in its share images. ([a8b23fa](https://github.com/IEvangelist/quayside/commit/a8b23fa), [779abf9](https://github.com/IEvangelist/quayside/commit/779abf9))

### Other fixes

- The engine switcher's cards stay one height. A long message, such as Docker Engine's connection error, shows on one line, and the full text appears on hover. ([a8b23fa](https://github.com/IEvangelist/quayside/commit/a8b23fa))
- The website's share images show Docker's logo on its blue tile again, instead of a black square. ([a8b23fa](https://github.com/IEvangelist/quayside/commit/a8b23fa))

## [0.9.0] - 2026-12-26

Quayside 0.9.0 helps you write better Dockerfiles and ship better images. The Builds page has a Dockerfile workbench that checks a Dockerfile before you build, explains each instruction and fixes much of what it finds, and image detail opens on a Readiness tab that says whether an image is ready to publish.

### Dockerfiles

- The Builds page has a Dockerfile workbench. Open a Dockerfile, or drop one or its folder on the page, and Quayside checks it without AI: shell-form `CMD` and `ENTRYPOINT`, an image that runs as root, secrets in `ARG` or `ENV`, a `COPY .` before installing dependencies, package caches left in layers, build tools in the final image, a missing or incomplete `.dockerignore`, and more: 43 checks in all. Each finding is marked on its line and says why it matters and how to fix it. The Builds page lists the Dockerfiles you've checked, with their counts. ([b3372e2](https://github.com/IEvangelist/quayside/commit/b3372e2))
- Quayside makes about half of the fixes for you, after showing each change as a diff. It writes only if the file hasn't changed since it was checked, and can create the `.dockerignore`. `# quayside ignore=<rule>` above an instruction turns a check off, and so does Docker's `# check=skip=` for the checks that match Docker's own.
- Press an instruction's keyword to read what it does and what catches people out. **Learn** explains `CMD` and `ENTRYPOINT` (with Docker's table of what runs), exec and shell form, `ARG` and `ENV`, layers and the cache, and multi-stage builds. ([b3372e2](https://github.com/IEvangelist/quayside/commit/b3372e2))
- **Base Image** lists smaller images of the same version, such as `-slim`, `-alpine`, distroless and chiseled images, with their download size from the registry and what you give up. **Use This Image** changes the `FROM` line.
- A build's Dockerfile tab shows the same findings, and the build dialog says how many there are before you build. ([b3372e2](https://github.com/IEvangelist/quayside/commit/b3372e2))

### Publish readiness

- Image detail opens on a new **Readiness** tab that says whether the image is ready to publish. It checks the user it runs as, its health check, whether your program gets `SIGTERM`, secrets in its environment, history and files, wasted space, files anyone can write to, its vulnerability scan, SBOM, OCI labels and tag, and suggests a smaller base image. **Check Readiness** on a finished build opens it. ([b3372e2](https://github.com/IEvangelist/quayside/commit/b3372e2))

### Agents

- New `check_dockerfile` and `get_image_readiness` tools give agents the same checks, and **Optimize Dockerfile** starts from them. ([b3372e2](https://github.com/IEvangelist/quayside/commit/b3372e2))

### Other fixes

- Docker Engine's logo is in color now: Docker's black whale on its blue tile, so a ready Docker Engine no longer looks grayed out next to engines that aren't installed. ([#92](https://github.com/IEvangelist/quayside/issues/92))
- Images with no recorded build time, such as recent `ubuntu` images, show `—` under **Created** instead of "57 years ago". They sort after dated images. ([#90](https://github.com/IEvangelist/quayside/issues/90))
- On Windows, **Get Docker Engine** retries Ubuntu setup once if WSL fails and Ubuntu is still missing. If the retry works, Docker Engine setup continues in the same job. Thanks to [Sébastien Ros](https://github.com/sebastienros) for his first contribution. ([#91](https://github.com/IEvangelist/quayside/pull/91))

## [0.8.5] - 2026-12-25

Quayside 0.8.5 makes dictation feel live: with the on-device model, your words appear in the question field as you say them. It also fixes handing an answer off to VS Code, and keeps the update history short.

### Dictation

- Dictating with the on-device model shows your words in the question field while you say them, instead of all at once after you stop. Quayside now keeps the model loaded between dictations, so stopping no longer waits up to 20 seconds while the model loads again. The first dictation after a while waits a few seconds for the model to load; keep talking, and your words appear once it's ready. The model unloads 10 minutes after the last dictation. ([1987129](https://github.com/IEvangelist/quayside/commit/1987129))
- With Windows speech recognition, the words being recognized also show in the field, not in a line under it. ([1987129](https://github.com/IEvangelist/quayside/commit/1987129))

### Other fixes

- **Hand Off › Continue in VS Code** opens VS Code's chat again. It failed with "Not allowed to open url" because Quayside's list of links it may open didn't include VS Code's chat link. ([1987129](https://github.com/IEvangelist/quayside/commit/1987129))
- Update history in Settings › About shows the five latest updates, with **Show All** for the rest. ([1987129](https://github.com/IEvangelist/quayside/commit/1987129))

### Website

- The home page's architecture diagram shows more of what Quayside reaches and who calls it: a Kubernetes cluster or a registry beside the engine, and Quayside's AI assistant and Aspire beside your tools. Extensions connect through both the window and the Docker API, callers that can't reach what you picked dim, and every path's description was checked against the docs and the code. ([61741ae](https://github.com/IEvangelist/quayside/commit/61741ae))
- The architecture diagram spans the page with its details underneath, and keeps every name whole on a phone. The engine bar stays pinned over it and the compatibility matrix, which follow the engine you pick. ([61741ae](https://github.com/IEvangelist/quayside/commit/61741ae))
- Each section heading on the home page has a link, shown on hover like the docs' headings. ([61741ae](https://github.com/IEvangelist/quayside/commit/61741ae))
- Opening a feature's engine support list keeps it where it was on screen, instead of shifting the page. ([61741ae](https://github.com/IEvangelist/quayside/commit/61741ae))
- The vulnerability scanning card names Syft, which lists each image's packages and writes its SBOM, beside Trivy and Grype. ([61741ae](https://github.com/IEvangelist/quayside/commit/61741ae))

## [0.8.4] - 2026-12-24

Quayside 0.8.4 traces each click from the window down to the engine commands, and adds structured logs and new metrics to the telemetry it exports. The AI page's Agents section is easier to read, the update history links to each release, and the website explains how the parts fit with diagrams and an interactive stack map.

### Diagnostics

- A click in the window reads as one trace from start to finish: the window's call in `quayside-ui`, the command it ran in `quayside`, steps such as reading an image's layers, then the engine commands. Structured logs record what happened, such as a container stopped, an image pulled, an engine going down or an agent connecting, each linked to the trace that caused it. New metrics cover whether the engine answers, its images and volumes, Docker API clients, connected agents, Quayside's memory and uptime, and telemetry it couldn't send. See [OpenTelemetry and Aspire](https://ievangelist.github.io/quayside/docs/opentelemetry). ([2dfb2fc](https://github.com/IEvangelist/quayside/commit/2dfb2fc))

### Agents

- The Agents section of the AI page is easier to read. **Permissions** puts each engine's, cluster's and sandbox's policy first, then a small table of what Ask First, Allow Changes and Read Only do with reads, changes and risky changes, in place of the wall of tool names. **See all tools** still lists every tool. **Connect an agent** keeps the one-click buttons up front and puts the raw configuration under **Copy the configuration yourself**. Before any agent has done anything, setup comes first and the empty activity lists fold into one line. ([5cd2aa4](https://github.com/IEvangelist/quayside/commit/5cd2aa4))

### Updates

- The update history in **Settings** > **About** is a table now. Each version links to its release notes, **Changes** opens every change since the version you updated from, and it shows when you installed it, down to the minute. The version you're running and preview builds are marked. ([fb9f612](https://github.com/IEvangelist/quayside/commit/fb9f612))

### Website

- Diagrams show how the parts fit: how the window, Docker clients and agents reach your engine, on the home page and Introduction, and where a Docker client's request goes, engine states and moves, an agent's tool call, a trace in Aspire, a sandbox's way out, the assistant's steps and an update, on their docs pages. They follow the site's light or dark theme, screen readers hear a description of each, and the Markdown copies of the docs carry them as Mermaid. ([7c45f1e](https://github.com/IEvangelist/quayside/commit/7c45f1e))
- The home page's architecture diagram is interactive. Build the path a call takes by picking an engine, one of Quayside's ways in (the window, the Docker API or the MCP server) and who's calling: you, the docker CLI, Compose, Testcontainers, VS Code, an extension or an AI agent. Each pick lights its part of the path and keeps the others, and selecting any box, the core included, shows what it does on the engine you picked. For Testcontainers the panel also gives each language's `DOCKER_HOST`, with a copy button, and lists what the samples run. ([3b64eca](https://github.com/IEvangelist/quayside/commit/3b64eca), [b69aa4c](https://github.com/IEvangelist/quayside/commit/b69aa4c))
- The docs sidebar's sections, and pages with pages under them, fold away. The section and page you're reading start open. ([3b64eca](https://github.com/IEvangelist/quayside/commit/3b64eca))

### Other fixes

- Screen readers now hear **Undo Change** in its name on the AI page's file changes, so voice control finds it by what it says. ([5cd2aa4](https://github.com/IEvangelist/quayside/commit/5cd2aa4))

## [0.8.3] - 2026-12-23

Quayside 0.8.3 runs the nightly build of the Aspire dashboard, 17.1 today. Earlier versions ran an image Microsoft stopped updating at 9.5.2.

### Aspire dashboard

- **Start Dashboard** on the OpenTelemetry tab of Diagnostics now runs `mcr.microsoft.com/aspire/nightly/dashboard`. Quayside used `mcr.microsoft.com/dotnet/aspire-dashboard`, whose last release is 9.5.2. A dashboard that's already running keeps the old image until you select **Stop**, then **Start Dashboard**; Quayside then replaces it and keeps its sign-in. Quayside pins the new image instead of the old one, so cleanups can remove the old one. ([a70786c](https://github.com/IEvangelist/quayside/commit/a70786c))

## [0.8.2] - 2026-12-23

Quayside 0.8.2 adds Sandboxes, which run a container on its own kernel with only the network access you list, and Cloud networks, which connect a container network to Azure, AWS, Google Cloud or your own network. It also runs the Aspire dashboard on your engine with one button, can move Docker Engine's data to a disk of its own, and lets you pin images so Quayside never deletes them. It includes everything listed for 0.8.1, which wasn't published.

### Sandboxes

- A new Sandboxes page runs a container on its own kernel, through gVisor, Kata Containers or libkrun when Docker Engine or Podman has one, or in its own VM on Apple containers. **Check** starts a small container with the runtime and compares its kernel with the engine's before Quayside offers it. Engines without one (WSL Containers, Docker Desktop) say so. ([d0a05e6](https://github.com/IEvangelist/quayside/commit/d0a05e6))
- A sandbox has no network unless you list hosts. Listed hosts are reached on ports 80 and 443 through an egress gateway Quayside runs next to it; nothing else gets out. Folders you share are read-only unless you mark them writable. ([d0a05e6](https://github.com/IEvangelist/quayside/commit/d0a05e6))
- Before a sandbox first starts, Quayside shows everything it can reach and change, and starts it only when you approve that. ([d0a05e6](https://github.com/IEvangelist/quayside/commit/d0a05e6))
- **Hand to Agent** gives one agent a key to one sandbox. Its MCP server then offers only that sandbox: read it, start it, stop it and run commands in it. Changes inside it run without a dialog unless you choose Ask First, and **Revoke Access** ends it. Other agents get the same sandbox tools, which ask first under the sandbox's own policy on the AI page. ([d0a05e6](https://github.com/IEvangelist/quayside/commit/d0a05e6))
- The Run dialog has a Kernel choice when the engine has a checked runtime, and container details say whose kernel a container runs on. ([d0a05e6](https://github.com/IEvangelist/quayside/commit/d0a05e6))

### Cloud networks

- Reach private resources in Azure, AWS, Google Cloud or your own network from your containers. **Cloud networks** on the Deploy page connects a container network to a cloud network over IPsec (Azure VPN Gateway, AWS Site-to-Site VPN, Google Cloud VPN) or WireGuard. Quayside runs a gateway container on the network, routes that network's running containers through it, including ones that start later, and can send private DNS zones such as `privatelink.database.windows.net` to a DNS server in the cloud. Keys and shared keys stay in your system's credential store. It works on WSL Containers, Docker Engine and Podman; Apple containers can't share a network, so the page says it isn't available there. The docs have setup guides for each cloud. ([6fc1deb](https://github.com/IEvangelist/quayside/commit/6fc1deb))

### Diagnostics in the Aspire dashboard

- **Start Dashboard** on the new OpenTelemetry tab of Diagnostics runs the Aspire dashboard as a container on your engine and sends it everything Quayside does. **Open Dashboard** opens it already signed in. It listens only on this computer and accepts only Quayside's key. See [OpenTelemetry and Aspire](https://ievangelist.github.io/quayside/docs/opentelemetry). ([2dfb2fc](https://github.com/IEvangelist/quayside/commit/2dfb2fc)) ([42352f9](https://github.com/IEvangelist/quayside/commit/42352f9))
- In Aspire, each engine CLI (`wslc`, `docker`, `podman`) is its own resource, so a Docker client's request reads `quayside` then the commands it ran. Each container is a resource too, with charts for CPU, memory, network, disk and processes, and the call-duration chart marks the slowest calls with dots that open their traces. ([42352f9](https://github.com/IEvangelist/quayside/commit/42352f9))
- **Open in Dashboard** on any call in the call log opens its trace in Aspire, or in the trace viewer you set for your own collector. ([42352f9](https://github.com/IEvangelist/quayside/commit/42352f9))
- The window's own calls lead their traces too: refreshing a page is one trace with the engine commands it ran under it, in Aspire and under **Calls it made** in the call log. ([f82fc2e](https://github.com/IEvangelist/quayside/commit/f82fc2e))
- Diagnostics has tabs: Overview, Calls, Performance and OpenTelemetry. The call log holds still while you read it: new calls wait behind **Show N New**, or turn on **Live**. It shows 50 calls at a time, with **Show More**. ([42352f9](https://github.com/IEvangelist/quayside/commit/42352f9))
- The Performance table has a trend line for each operation, with failures marked, and keeps its numbers until you select **Update**. ([42352f9](https://github.com/IEvangelist/quayside/commit/42352f9))
- The OpenTelemetry settings lead with the Aspire dashboard and the last half hour of what went out. Your own collector's settings sit in their own section below. ([42352f9](https://github.com/IEvangelist/quayside/commit/42352f9))

### Engine data on a disk of its own

- Storage has an **Engine disks** section for Docker Engine in a WSL distro and Quayside's Kubernetes cluster. It shows how full each one's disk is and how large it can grow. ([fdfcd91](https://github.com/IEvangelist/quayside/commit/fdfcd91))
- **Move to Its Own Disk** moves the engine's images, containers, volumes, build cache and settings onto a data disk next to its distro: a dynamic virtual disk whose file takes only the space its data needs. Updating or resetting the distro no longer touches that data. The engine stops while its data is copied, and the old copy goes only once the engine shows the same images, containers and volumes from the new disk. If anything fails, the data stays where it was. ([fdfcd91](https://github.com/IEvangelist/quayside/commit/fdfcd91))
- **Raise Limit…** lets a data disk grow larger, up to 64 TiB. The engine stops for a moment while the limit goes up. A limit can't be lowered. ([fdfcd91](https://github.com/IEvangelist/quayside/commit/fdfcd91))
- A new Kubernetes cluster gets a data disk from the start. ([fdfcd91](https://github.com/IEvangelist/quayside/commit/fdfcd91))
- A data disk close to its limit shows up on the AI page as **Data disk almost full**, next to the existing warning for a nearly full drive. ([fdfcd91](https://github.com/IEvangelist/quayside/commit/fdfcd91))
- Moving Docker Engine's data to another folder takes its data disk along. ([fdfcd91](https://github.com/IEvangelist/quayside/commit/fdfcd91))
- Docker Engine whose daemon isn't running in a running distro now reads as stopped, with **Start**, instead of unreachable. ([fdfcd91](https://github.com/IEvangelist/quayside/commit/fdfcd91))

### Engines

- **Reset** on each running engine in Settings > Engines puts it back to a clean state. **Reset the System…** stops and starts WSL Containers' session, Docker Engine's WSL distro or the Podman machine, and keeps your images, containers and volumes. **Delete Everything…** also removes every container, image, volume, network you created and the build cache. Each asks first and lists exactly what goes, counted from the engine. Quayside's Kubernetes cluster has the same two choices in Settings > Kubernetes. ([81d457b](https://github.com/IEvangelist/quayside/commit/81d457b), [0d3aab4](https://github.com/IEvangelist/quayside/commit/0d3aab4))

### Builds

- The Builds page lists the engine's BuildKit builders, from `docker buildx ls`, with each one's driver, status, BuildKit version and platforms, and the build cache's size with **Clear Cache**. ([81d457b](https://github.com/IEvangelist/quayside/commit/81d457b))
- WSL Containers now shows its build cache on the Storage page and can clear it, as Docker Engine could. Quayside reaches it through the Docker Engine that WSL Containers' session runs. ([81d457b](https://github.com/IEvangelist/quayside/commit/81d457b))
- `get_disk_usage` gives agents the engine's BuildKit builders too, and `prune_build_cache` works on WSL Containers. ([81d457b](https://github.com/IEvangelist/quayside/commit/81d457b))

### Pinned images

- Pin an image from its menu on the Images page or its details page, and Quayside won't delete it. Remove, Remove Unused Images, Storage's Remove Unused, removing a selection, and Ask Quayside or an MCP agent all leave a pinned image in place. A pin covers every tag of the repository on every engine, and a mark beside the name shows it. ([f19a192](https://github.com/IEvangelist/quayside/commit/f19a192))
- Quayside pins the Aspire dashboard image (`mcr.microsoft.com/dotnet/aspire-dashboard`) because it uses it. You can unpin it after a confirmation. ([c2b03db](https://github.com/IEvangelist/quayside/commit/c2b03db))

### Install with WinGet

- `winget install IEvangelist.Quayside` installs Quayside per user, and `--scope machine` installs the `.msi` for every account. Quayside keeps updating itself afterwards, and `winget upgrade --all` leaves it alone. ([b6a63c3](https://github.com/IEvangelist/quayside/commit/b6a63c3))

### Website

- The website's footer has an icon beside every link, the logos of the engines Quayside works with, a link to the latest release notes with its date, and buttons for GitHub, releases, the blog's RSS feed and [davidpine.dev](https://davidpine.dev). ([623fdab](https://github.com/IEvangelist/quayside/commit/623fdab))

### Other fixes

- Explore's GitHub tab reads the owner from a pasted `ghcr.io/owner/app` reference or a github.com link. Text that can't be a user or organization name, such as a search carried over from another tab, now shows a hint and example owners instead of a "That isn't a GitHub user or organization name" error. ([#82](https://github.com/IEvangelist/quayside/pull/82))

## [0.8.0] - 2026-12-23

Quayside 0.8.0 lets you size the Ask Quayside dock or give it the whole window, and moves dictation to its own section on the AI page, where you can download, cancel and remove the speech model. It also fixes removing untagged images.

### Ask Quayside's dock

- Drag the left edge of the Ask Quayside dock to make it wider or narrower, or focus the edge and use the arrow keys. Double-click the edge to put it back. Quayside remembers the width. ([7c179e0](https://github.com/IEvangelist/quayside/commit/7c179e0))
- **Full Screen** in the dock's header gives the conversation the whole window. Quayside remembers that too, until you exit full screen. ([7c179e0](https://github.com/IEvangelist/quayside/commit/7c179e0))

### Dictation on the AI page

Dictation has its own section on the AI page, out from under Provider. It shows the on-device speech model, Nemotron 3.5 ASR, with how much space it takes or how big the download is. **Download** shows a progress bar with **Cancel**; once it's installed, **Show in Folder** and **Remove** sit beside it. The mic shows the download is running instead of asking again. ([79048f6](https://github.com/IEvangelist/quayside/commit/79048f6))

### Other fixes

- The MCP server card on the AI page lists connected agents by name, grouped when one agent connects more than once (GitHub Copilot CLI ×2). Agents that haven't finished connecting are counted instead of each showing up as "Connecting…". What agents can do is now a set of labels per group instead of long comma-separated lists. ([a0e7cdc](https://github.com/IEvangelist/quayside/commit/a0e7cdc))
- Removing an image that has a repository but no tag now works. Quayside used to ask the engine for the bare repository name, which the engine reads as `:latest`, so it failed with "No such image." It now removes the image by its ID. ([a8245c9](https://github.com/IEvangelist/quayside/commit/a8245c9))
- The status bar's Activity button names the job that's running, and screen readers hear the same name. ([79048f6](https://github.com/IEvangelist/quayside/commit/79048f6))

## [0.7.1] - 2026-12-23

Quayside 0.7.1 is a fixes release. When an engine, kubectl or a tool fails, Quayside now shows the line that says why, where before it showed an empty list or "reported an error without details." Installing Docker Engine on Windows works on a PC that has WSL but no Linux distro.

### Errors that say what went wrong

- A failed install, pull or build shows the reason even when the tool printed it on standard output, as WSL does. When a tool prints nothing, the message names the tool and its exit code instead of "The engine reported an error without details." ([#74](https://github.com/IEvangelist/quayside/pull/74))
- When a command fails after printing progress, as `docker build` does, the error message is the line that reports the error, not the first progress line. A failure that printed only warnings shows them. ([#78](https://github.com/IEvangelist/quayside/pull/78))
- With Apple's containers, a list that the `container` CLI prints in a form Quayside can't read shows an error that quotes the output. Before, every container, image, network or volume looked gone, and the events stream reported them all removed. A `container` command that fails is no longer read as the engine's status or version, and its error is shown as the reason. ([#75](https://github.com/IEvangelist/quayside/pull/75))
- If Podman lists its machines in a form Quayside can't read, Quayside shows that as the reason it can't reach Podman. Before, it took that output as "no machine" and offered **Set Up**, which runs `podman machine init` and fails beside the machine that's already there. A running state written `"True"` also reads as running now. ([#76](https://github.com/IEvangelist/quayside/pull/76))
- The Kubernetes browser says why when kubectl's list of resource kinds can't be read, instead of showing an empty catalog. A partial object list shows the error that cut it short, not only "forbidden" errors. A kubectl failure that printed only `Warning:` lines shows those warnings instead of "kubectl reported an error without details." ([#77](https://github.com/IEvangelist/quayside/pull/77))
- Dictation reports a speech recognizer that crashed as a failure, with its last output, instead of using whatever text it printed before it stopped. ([#80](https://github.com/IEvangelist/quayside/pull/80))
- When Quayside can't read where WSL keeps an engine's distro, the data location says why. Before, it said the distro "may not be a WSL distro". ([#80](https://github.com/IEvangelist/quayside/pull/80))

### Docker Engine on Windows without a distro

Installing Docker Engine on a PC with WSL but no Linux distro failed: Quayside misread WSL's "no installed distributions" message as a distro called "You" ([#72](https://github.com/IEvangelist/quayside/issues/72)). It now installs Ubuntu first, picks only an Ubuntu, Debian or Fedora distro, skips Podman's and Rancher Desktop's own VMs, and adds the distro's own user to the `docker` group. ([#74](https://github.com/IEvangelist/quayside/pull/74))

### Other fixes

- Pre-release and development builds of an engine, such as Podman `5.0.0-rc1` or `6.0.0+dev`, report their version instead of reading as unreachable, and they compare correctly against the minimum version. ([#78](https://github.com/IEvangelist/quayside/pull/78))
- A container whose CPU reading the engine didn't have (`--` or `N/A`) shows "—" for CPU instead of 0%. ([#79](https://github.com/IEvangelist/quayside/pull/79))
- On Docker Engine and WSL Containers, a Compose app in a folder whose name has a comma keeps its whole folder and file path. Before, the path was cut at the comma. ([#79](https://github.com/IEvangelist/quayside/pull/79))
- Moving between detail pages reuses inspect results less than 5 seconds old instead of running the engine's `inspect` again. Engine events still refresh them. ([aebbb2d](https://github.com/IEvangelist/quayside/commit/aebbb2d))
- A burst of engine events no longer starts a second list command while one is still running. Quayside waits for it to finish, then refreshes once. ([aebbb2d](https://github.com/IEvangelist/quayside/commit/aebbb2d))
- MCP app pages only run handlers they registered, whatever method name a host message carries. ([178dc08](https://github.com/IEvangelist/quayside/commit/178dc08))
- The Quayside website's home page shows how to say the name: /ˈkiː.saɪd/, "key-side". Switching the website between light and dark no longer shifts the page. ([355943b](https://github.com/IEvangelist/quayside/commit/355943b))

## [0.7.0] - 2026-12-22

Quayside 0.7.0 sends its Diagnostics call log to OpenTelemetry, so every engine command, Docker client request and agent tool call shows up as a trace in the Aspire dashboard, Jaeger or any collector. Agents can now run commands and containers on your engines, inside limits you set per engine and Kubernetes context, and Quayside installs and updates Podman and Docker Engine on macOS and Linux.

### Diagnostics in OpenTelemetry

The Diagnostics call log can go to an OpenTelemetry collector as traces, metrics and logs. ([0c8250e](https://github.com/IEvangelist/quayside/commit/0c8250e), [67225b6](https://github.com/IEvangelist/quayside/commit/67225b6))

- Quayside sends every engine command, stream, network request, Docker client request, agent tool call and app call as a trace span, call counts and durations as metrics, and failures as logs. Turn it on, set the endpoint and headers, and pick what to send in the new OpenTelemetry section of Diagnostics, or set `OTEL_EXPORTER_OTLP_ENDPOINT`. Headers such as an API key are kept in the credential store.
- In the call log, an engine command run for a Docker client's request or an agent's tool call shows **Called by** with a link to that request, and the request lists **Calls it made**. Each call shows its trace ID.
- Downloads of engines, tools, the AI runtime and updates show in the call log too.
- In the Diagnostics call log, a Docker client's request or an agent's tool call shows the calls it made as a waterfall on its own timeline, so you can see which command took the time.
- When the OpenTelemetry collector can't be reached, Quayside keeps what it hasn't sent and tries again, waiting longer each time up to a minute, instead of dropping it. Docker clients' constant health checks count toward the metrics without filling the traces.
- The OpenTelemetry switch can't be turned off while `OTEL_EXPORTER_OTLP_ENDPOINT` is set, since the variable keeps export on.

### Agents can do more, within limits you set

Agents connected to Quayside's MCP server can change things on your engines, and you decide how much. ([4df69f3](https://github.com/IEvangelist/quayside/commit/4df69f3), [bbc52a0](https://github.com/IEvangelist/quayside/commit/bbc52a0))

- Agents can run a command in a container, run a container from an image, open a compose file as an app, and show you a page in Quayside. Running a command always asks and shows the exact command; new containers publish ports on this PC only.
- Set what agents may do for each engine and Kubernetes context: **Ask First**, **Allow Changes** (deletions still ask) or **Read Only**.
- **Recent file changes** on the AI page lists what agents changed in compose files, Dockerfiles and `.dockerignore`, with **Undo Change**.
- Agents can read what happened on the engine lately with `get_events`, and follow containers, apps, insights or logs to hear when they change.
- Agents that show MCP Apps, such as the GitHub Copilot app, show container stats, insights, an app's services and file changes as views in the chat.
- Each app has a **Notes** tab for facts worth keeping; every assist and agent prompt about the app starts with them, and agents can read and add notes.
- **Add Skill** teaches VS Code and the Copilot CLI how to use Quayside well, and **Hand Off** continues an assistant answer in VS Code or the Copilot CLI.

### The assistant shows its work and offers to finish it

([c6f10a8](https://github.com/IEvangelist/quayside/commit/c6f10a8), [bbc52a0](https://github.com/IEvangelist/quayside/commit/bbc52a0))

- Turn on **Diagnose new problems in the background** and the assistant looks into each new problem with read-only tools, then tells you the answer is ready. It's off by default and capped at 5 an hour.
- Each step the assistant takes opens like a disclosure to the tool it used and what it read, starting with **Started from what Quayside found**, which shows the facts and instructions it was sent. This replaces **What was sent** under the answer.
- When the assistant proposes changes it hasn't made, the panel asks **Want Quayside to do this?** with **Do It** and **No Thanks**. **Do It** has it make them, each still waiting for your approval.
- Fix with AI, Diagnose and the other assists keep the follow-up field at the bottom, with the model picker, the microphone and the send arrow, the same field as Ask Quayside's. The AI page's question field is that field too, and **Send** is now an arrow, as in the GitHub Copilot app. While you dictate, bars beside the microphone show how loud it hears you.
- In the dialog the conversation scrolls between the title and the field, and it follows new output while you're at the bottom. **Copy** sits beside each answer's usage line; the disclaimer and **Ask Again** under the answer are gone.

### Engines on macOS and Linux

On macOS and Linux, Quayside installs and updates Podman and Docker Engine for you. A Mac uses Homebrew, with Docker Engine running in Colima, or Podman's installer package on Apple silicon. Linux uses apt or dnf and asks for your password first. An engine installed some other way is left alone. ([#56](https://github.com/IEvangelist/quayside/issues/56), [#67](https://github.com/IEvangelist/quayside/pull/67))

### Other fixes

- Quayside opens where you left it, at the same size and position, maximized or full screen if it was, including after an update. If that screen is gone, it opens on one that's there. ([7c5e090](https://github.com/IEvangelist/quayside/commit/7c5e090))
- Explore's tab bar shows the selected registry's account as an avatar (your GitHub picture for GitHub) that opens how you signed in, which engine keeps the token, and **Sign In Again**, **Registry Settings** and **Sign Out**. The tabs no longer show a scrollbar. ([12fd0c8](https://github.com/IEvangelist/quayside/commit/12fd0c8))
- The Images page's empty state uses the same container drawing as every other page. ([12fd0c8](https://github.com/IEvangelist/quayside/commit/12fd0c8))
- On the Compatibility page, an engine this computer can't run, such as Apple Containers on Windows, says **Not available** instead of showing **Checking…** forever. ([3d6e896](https://github.com/IEvangelist/quayside/commit/3d6e896))

## [0.6.1] - 2026-12-22

Quayside 0.6.1 brings its assists to the agents you already use: VS Code, the Copilot CLI and Claude Desktop get them as slash commands, and each one is a single click to set up from the AI page. Testcontainers for .NET, Node.js, Java, Go and Python now run against every engine through Quayside, and signing in to GitHub's registry happens in the dialog. Volumes gets multi-select, and Linux gets Arm64 builds.

### Quayside's assists in your agent

Outside agents now get the same assists and insights as the AI page, built from the same facts. ([27a0320](https://github.com/IEvangelist/quayside/commit/27a0320))

- Agents get Quayside's assists as prompts, slash commands in VS Code and the Copilot CLI: what needs attention, diagnose a container or an app, fix an insight, harden an app, free up space, why a container is slow, and optimize a Dockerfile. Container, app and image names, build ids and insight ids complete as you type.
- Agents can read the same insights as the AI page with `get_insights`, even with Quayside's window closed.
- **Add to VS Code**, **Add to Copilot CLI** and **Add to Claude Desktop** on the AI page put Quayside in the agent's configuration without copying JSON, and **Update** fixes an entry that points at an old copy.
- When an agent asks to change something while you're in another window, the notification names the agent and what it wants to do.

### Testcontainers on every engine

Testcontainers for .NET, Node.js, Java, Go and Python run their checks through Quayside's Docker API on WSL Containers, Docker Engine, Podman and Apple's containers. ([ae6562f](https://github.com/IEvangelist/quayside/commit/ae6562f), [d9b90e0](https://github.com/IEvangelist/quayside/commit/d9b90e0))

- Testcontainers for Go, Java and Python work on WSL Containers, as Testcontainers for .NET already did. Random ports asked for as port 0 (Go and Node.js), Ryuk mounting the pipe in `DOCKER_HOST` (Go and Java), and the extra volume Python's Docker client asks for with each bind no longer fail container creation.
- Testcontainers' Ryuk starts through Quayside's Docker API on Docker Engine, where it runs as root and Quayside's socket turned it away, and Testcontainers for Go starts containers on Podman, which only knows its default network as `podman`.

### GitHub's registry sign-in in the dialog

Signing in to GitHub's registry no longer needs a terminal. When the GitHub CLI isn't signed in, or its sign-in can't use packages, **Continue with GitHub** starts its browser sign-in from the dialog: copy the one-time code, approve Quayside on github.com, and the dialog finishes on its own. A `GH_TOKEN` or `GITHUB_TOKEN` without package access no longer hides the CLI's own sign-in. The sign-in dialog is also tidier: providers sit in an even grid, the host field only shows when a registry needs one, and each way of signing in is one short panel. ([5b3977b](https://github.com/IEvangelist/quayside/commit/5b3977b))

### Selecting and deleting volumes

Volumes works like Images and Containers when you clean up. ([#60](https://github.com/IEvangelist/quayside/pull/60))

- Volumes has checkboxes, with **Delete…** for every selected volume.
- Shift+click a checkbox in any list to select or clear every row between it and the last one you clicked.
- Confirmation dialogs wrap long names, such as an anonymous volume's 64-character ID, so **Delete Volume** and **Cancel** stay in view.

### Linux on Arm64

Linux now has Arm64 builds too: an AppImage, a `.deb` and an `.rpm`, which update like the x64 ones. ([#57](https://github.com/IEvangelist/quayside/pull/57))

### Other fixes

- Starting or moving a compose app with `restart: unless-stopped` or `on-failure` no longer fails on WSL Containers. Versions from 3.0.5 get `always` in their place, earlier ones run without a restart policy, and the app log says what changed. ([#59](https://github.com/IEvangelist/quayside/issues/59), [eeffd5e](https://github.com/IEvangelist/quayside/commit/eeffd5e))
- The empty-state container is drawn from a 3D model of a 20 ft container, lit per face, with the tumbleweed rolling along its ground. ([9f85350](https://github.com/IEvangelist/quayside/commit/9f85350))
- Quayside is no longer published to WinGet. Installs from WinGet keep updating themselves from GitHub. ([#51](https://github.com/IEvangelist/quayside/pull/51))
- The Quayside website leads with your operating system: on macOS and Linux the download buttons, install picker and engine list put that OS first. ([08bc7f8](https://github.com/IEvangelist/quayside/commit/08bc7f8))
- Open **Contributors** from the Quayside website's header or footer for GitHub profiles and AI credits. ([bf02038](https://github.com/IEvangelist/quayside/commit/bf02038))

## [0.6.0] - 2026-12-21

Quayside 0.6.0 brings your private registries into Explore, with sign-in for Azure, AWS, Google Cloud and any other host. You can speak your questions to Ask Quayside, and a failed call in Diagnostics now shows everything it printed and can ask the assistant why or open a bug report. It also fixes a startup crash on Linux and closes security and data-loss bugs found in a second review of the whole app.

### Private registries in Explore

Explore shows your registry sign-ins and lists the repositories in registries you add. ([#43](https://github.com/IEvangelist/quayside/pull/43))

- The right end of the tab bar says whether you're signed in to the selected registry, with **Sign In**, **Sign In Again** and **Sign Out**. Every registry you're signed in to gets a tab.
- The **+** after the tabs adds a private registry, such as Azure, AWS, Google or your own, as a tab that stays. It lists the registry's repositories or opens one by name.
- Private tags, manifests and files read with your sign-in, including tokens from the Azure, AWS and Google Cloud CLIs.
- Signing in starts with a choice of provider, and Registries now sits second in Settings with **Browse** to open each one in Explore.

### Dictation and a model picker in Ask Quayside

The question field stays at the bottom of the Ask Quayside panel while the conversation scrolls above it, with a model picker and a microphone beside it. ([31307d1](https://github.com/IEvangelist/quayside/commit/31307d1))

- Select the microphone to say your question. What you say appears in the field, and nothing is asked until you press **Ask**, and Esc throws away what it heard.
- The **Dictation** setting on the AI page picks Windows or macOS speech recognition, or NVIDIA's Nemotron 3.5 ASR on your computer so the audio never leaves it. Quayside asks before downloading the model, about 500 MB.
- The model picker switches models for the conversation: with GitHub Copilot the next follow-up uses the new one, and with other providers the next conversation does.

### Diagnostics for failed calls

A failed call in Diagnostics shows its exit code and everything it printed: a command's full error output, an app call's details, or the stack trace (and component stack) of an error in Quayside's window. Secrets are masked and the last 16 KB is kept. Under a failed call, **Diagnose** asks the assistant why it failed (while AI is on), and **Report Bug** opens a GitHub issue with the masked command, exit code, error and output filled in. ([#48](https://github.com/IEvangelist/quayside/pull/48))

### Sidebar and engines

- The sidebar groups its pages: **Engine** for what's on the engine in use (Containers, Apps, Images, Builds, Volumes, Networks), **Workflows** for Explore, Deploy, Kubernetes, Security and Storage, and Extensions, AI, Diagnostics and Settings pinned at the bottom. In the collapsed sidebar a line splits the groups. ([#42](https://github.com/IEvangelist/quayside/pull/42))
- The engine picker, the welcome page and Settings list the engines this computer can't run, dimmed, with the reason: Apple Containers needs a Mac with Apple silicon, and WSL Containers runs only on Windows. ([fb5f72d](https://github.com/IEvangelist/quayside/commit/fb5f72d))
- The macOS preview now comes as two disk images, one for Apple silicon and one for Intel, in place of the universal one. Macs with the universal app update to the build for their own chip. ([#39](https://github.com/IEvangelist/quayside/pull/39))

### Security

- An extension's backend no longer listens on a port on this PC, where any local program or web page could call it. Calls go through the engine instead, and extensions installed earlier drop the old port on their first call. ([9f525c7](https://github.com/IEvangelist/quayside/commit/9f525c7))
- An extension can't read files on this PC through its UI page or slip settings into its backend bridge. The install confirmation lists every way a backend reaches the host, compose files that read from this PC are refused, and the docker CLI an extension runs can't copy or build from local paths. ([c9282a2](https://github.com/IEvangelist/quayside/commit/c9282a2))
- The MCP server hides multi-line `.env` values, mount options, build arguments and `ENV` values in image history, and secret-looking label values. **Allow for This Session** covers one engine or Kubernetes context, and scaling a workload always asks. Files outside the app's folder are read-only to agents. ([7cdfb70](https://github.com/IEvangelist/quayside/commit/7cdfb70))
- More passwords are hidden from AI providers and agents: `--requirepass`, `--password=`, `redis-cli -a`, MySQL's `-p<password>`, and settings ending in `PASS`, `PWD`, `SECRET`, `TOKEN` or `KEY`. Agents ask before reading a manifest from a registry that isn't a well-known public one or one your images come from. ([09dd809](https://github.com/IEvangelist/quayside/commit/09dd809))
- Secrets in the cluster browser hide kubectl's `last-applied-configuration` annotation, which held their values. Watch doesn't copy files from outside the app through symlinked folders. ([ed12e99](https://github.com/IEvangelist/quayside/commit/ed12e99))

### Clusters, apps and data kept safe

- A kubeconfig Quayside can't read (UTF-16, or locked by another program) is left alone instead of replaced, every kubeconfig write is atomic and keeps a symlinked file a link, and with several `KUBECONFIG` files the current context changes only when none sets one. ([ed12e99](https://github.com/IEvangelist/quayside/commit/ed12e99))
- Setting up Quayside's cluster can't delete an existing one when WSL is slow to answer, and starting or quitting can't leave a second k3s running. Watch keeps watching a file that git or an editor replaced. ([ed12e99](https://github.com/IEvangelist/quayside/commit/ed12e99))
- Starting an app no longer force-removes another container that has the same name; it says which container holds the name. ([3e35349](https://github.com/IEvangelist/quayside/commit/3e35349))
- Moving an app to another engine removes a volume whose copy failed and doesn't start what needs it. Moving engine or Quayside data checks for room first, removes what it copied when it fails or is cancelled, and starts the engine again. The docker CLI's `PATH` entry follows Quayside's data folder. ([3e35349](https://github.com/IEvangelist/quayside/commit/3e35349))
- Clearing build history removes logs left without a record. ([3e35349](https://github.com/IEvangelist/quayside/commit/3e35349))
- Updating Podman can no longer uninstall another program that happens to have the same version, and an engine installer is checked again right before it runs. ([09dd809](https://github.com/IEvangelist/quayside/commit/09dd809))
- Apple containers: temp files from saves, loads, builds and copies go when a client disconnects partway. ([21e4c8f](https://github.com/IEvangelist/quayside/commit/21e4c8f))

### Other fixes

- On Linux, Quayside no longer stops at "Quayside hit a problem" after you pick an engine. ([#45](https://github.com/IEvangelist/quayside/issues/45), [a8aac0a](https://github.com/IEvangelist/quayside/commit/a8aac0a))
- Starting or stopping a container while its Files tab is open no longer crashes the page. ([c9efbab](https://github.com/IEvangelist/quayside/commit/c9efbab))
- An image with two tags lists both, and selecting or removing one leaves the other. ([c9efbab](https://github.com/IEvangelist/quayside/commit/c9efbab))
- Code views no longer show another file's text when two files are the same length, such as two builds' Dockerfiles. ([c9efbab](https://github.com/IEvangelist/quayside/commit/c9efbab))
- Build, Kubernetes app and cluster-browser pages start fresh when they show another item, so logs don't mix between builds and a shell doesn't stay on the previous app's pod. ([c9efbab](https://github.com/IEvangelist/quayside/commit/c9efbab))
- Browsing a remote image's files stops a layer that unpacks to far more than its download, and stops on cancel. ([c9282a2](https://github.com/IEvangelist/quayside/commit/c9282a2))
- Compose apps that mount `/var/run/docker.sock` or another absolute Linux path start on Windows. Before, the path got backslashes and the engine refused it. ([70593f8](https://github.com/IEvangelist/quayside/commit/70593f8))
- Running an image from Explore that isn't pulled yet pulls it first, so large images no longer time out. ([70593f8](https://github.com/IEvangelist/quayside/commit/70593f8))
- Folders inside Docker Engine's own WSL distro (`\\wsl.localhost\Ubuntu\...`) work for bind mounts, copies and builds. ([70593f8](https://github.com/IEvangelist/quayside/commit/70593f8))
- Docker Engine in WSL is found on Windows in languages other than English, and checking engine versions no longer starts a stopped distro. ([70593f8](https://github.com/IEvangelist/quayside/commit/70593f8))
- Pasting into a terminal whose program isn't reading input no longer freezes Quayside, and reloading the window ends its terminals. ([329df27](https://github.com/IEvangelist/quayside/commit/329df27))
- About links to Quayside's privacy statement, terms of use and MIT license. ([c0d23ef](https://github.com/IEvangelist/quayside/commit/c0d23ef))
## [0.5.0] - 2026-12-21

Quayside 0.5.0 runs containers with Apple's `container` on Macs with Apple silicon, so the docker CLI, Compose and Testcontainers work there too. Testcontainers now works on WSL Containers, and the Kubernetes page sets up kubectl and a cluster for you. It also fixes bugs found in a review of the whole app, including piped input through the Docker API.

### Apple containers

On a Mac with Apple silicon, Quayside runs containers with Apple's `container` 1.8.0 or later, which boots each one in its own lightweight VM. ([fa14468](https://github.com/IEvangelist/quayside/commit/fa14468), [0b9ff0c](https://github.com/IEvangelist/quayside/commit/0b9ff0c))

- It's listed beside Docker Engine and Podman: **Start** starts Apple's services, and **Set Up** downloads the docker CLI Quayside drives them with.
- Quayside answers Docker's API for Apple's containers, so the docker CLI, Docker Compose and Testcontainers work with them, and so does every screen in Quayside: containers, logs, terminals, files, images, builds, volumes, networks and apps.
- Ports published without a host port get a free one on your Mac, containers reach your Mac as `host.docker.internal`, and Testcontainers' Ryuk reaches Quayside's Docker API from inside its VM.
- What Apple's containers can't do is turned off with the reason: pausing, restart policies, health checks, privileged containers, and joining a network after a container is made. Apple doesn't keep exit codes, so `docker run` reports 0.

### Testcontainers on WSL Containers

Testcontainers works with WSL Containers through Quayside's Docker API. ([2d25451](https://github.com/IEvangelist/quayside/commit/2d25451))

- It failed every test before: Ryuk, its clean-up container, asks to run privileged, which WSL Containers can't do, so Quayside now starts Ryuk without privileges, since it only needs the Docker socket. Testcontainers for .NET's modules, random ports, exec, file copies, networks, bind mounts, Dockerfile builds and host ports all pass.
- Ports published without a host port (`-p 8080`) show the port WSL Containers chose, instead of 0, to the docker CLI, Compose and Testcontainers.
- Settings > Docker API has a **.NET** button beside each pipe that copies the `npipe://./pipe/...` form .NET's Docker client and Testcontainers for .NET need, since they reject the docker CLI's `npipe:////./pipe/...`.

### Kubernetes set-up in a click

Until kubectl and a cluster are there, the Kubernetes button and page show a checklist with a button for each step: **Get kubectl**, then **Set Up Cluster** for Quayside's own k3s cluster (its disk goes in Quayside's data folder unless you choose one), or **Start Cluster** when it's stopped. On macOS and Linux it lists the kind and minikube commands to copy. Once Quayside's cluster runs, it's the context shown. With contexts but none picked, the Kubernetes page lists them to choose from. ([d5febdb](https://github.com/IEvangelist/quayside/commit/d5febdb))

### Other fixes

- Quayside opens on macOS. Every macOS build so far quit at once, because the macOS settings made the main window before Quayside's setup did. ([2d25451](https://github.com/IEvangelist/quayside/commit/2d25451))
- Piped input reaches containers through Quayside's Docker API on WSL Containers and Docker Engine in WSL. `echo hi | docker exec -i web cat` and `docker run -i ... < file` waited forever, because the end of the input never arrived. ([36d8591](https://github.com/IEvangelist/quayside/commit/36d8591))
- After switching engines, a Docker client still connected to the old one reconnects to the new one, instead of starting the old engine again. ([36d8591](https://github.com/IEvangelist/quayside/commit/36d8591))
- Removing one container while stopping another shows both as busy, and **Start All** and **Stop All** on a Compose group show on each row and can't be pressed twice. ([1a7664b](https://github.com/IEvangelist/quayside/commit/1a7664b))
- Reopening the engine list while an engine starts, sets up or installs keeps its button busy, so it can't run twice. ([1a7664b](https://github.com/IEvangelist/quayside/commit/1a7664b))
- An app's menu on the Apps page waits while the app has a job running, and an app with the same name on another engine no longer looks busy. ([1a7664b](https://github.com/IEvangelist/quayside/commit/1a7664b))
- Logs, builds and pulls keep streaming when a container prints bytes that aren't UTF-8. Before, the output stopped and the command stalled. ([36d8591](https://github.com/IEvangelist/quayside/commit/36d8591))
- Diagnostics no longer lists a call twice when the backend is slow to answer. ([93e95a4](https://github.com/IEvangelist/quayside/commit/93e95a4))

## [0.4.0] - 2026-12-21

Quayside 0.4.0 lets the tools built for Docker work on every engine, WSL Containers included: the docker CLI, Docker Compose, Testcontainers and Docker Desktop's extensions. It also runs a Kubernetes cluster for you, and adds a page to browse and edit everything on any cluster.

### Docker clients on every engine

Quayside serves the Docker Engine API, so the docker CLI, Docker Compose, Buildx, Testcontainers and VS Code's container tools work with the engine selected in Quayside. ([6edb967](https://github.com/IEvangelist/quayside/commit/6edb967), [4a2fd8e](https://github.com/IEvangelist/quayside/commit/4a2fd8e))

- On WSL Containers, which has no Docker API of its own, Quayside passes requests to the daemon inside its session, so BuildKit builds, `exec`, attaching and copying files behave as they do on Docker Engine, and published ports and folders from your PC work as they do in Quayside.
- Clients find it on Windows' default `docker_engine` pipe when nothing else uses it, or on `\\.\pipe\quayside-docker`. Settings > Docker API shows both, creates a `quayside` Docker context, and turns it off.
- On WSL Containers, containers reach your PC as `host.docker.internal`, `extra_hosts` with `host-gateway` works, and containers can mount `/var/run/docker.sock`, as Testcontainers' Ryuk does. What WSL Containers can't do, like privileged containers, is refused with the reason.
- **Get the docker CLI** in Settings > Docker API downloads the docker CLI, Docker Compose and Buildx into Quayside's own folder, checked against pinned checksums, and can add them to your PATH.
- Apps started with `docker compose` on WSL Containers show up in Quayside's app list, and the Compose CLI manages apps Quayside starts.
- Requests from Docker clients are in Diagnostics under **Docker clients**.

### Docker Desktop extensions

**Extensions** in the sidebar installs Docker Desktop extensions from Docker Hub's Marketplace, or from any image, on every engine. ([#11](https://github.com/IEvangelist/quayside/issues/11), [190e2b3](https://github.com/IEvangelist/quayside/commit/190e2b3))

- Before keeping one, Quayside shows what it gets: its backend's images, the Docker socket, privileges, ports and programs it runs on your PC.
- An extension's UI opens in Quayside, in Quayside's theme, and its `ddClient` calls run docker commands, list containers and images, reach its backend and show notifications. Extensions whose UI can't be framed, like Portainer, open in a window of their own.
- Backends run with Docker Compose against Quayside's Docker API, so they can mount `/var/run/docker.sock` and publish ports on WSL Containers too.

### A Kubernetes cluster and a browser for it

- Settings > Kubernetes sets up a single-node k3s cluster in its own WSL distro, in a folder you choose. It starts in seconds, works with every engine (WSL Containers included), adds a `quayside` context to your kubeconfig if you want it, and stops when Quayside quits. Reset empties it and Remove deletes its disk. ([4998659](https://github.com/IEvangelist/quayside/commit/4998659))
- **Load into Quayside's Cluster** on an image copies it from your engine into the cluster, so pods run it without a registry, and **Get kubectl** downloads kubectl when it isn't on your PATH. ([4998659](https://github.com/IEvangelist/quayside/commit/4998659))
- **Kubernetes** in the sidebar browses everything on a cluster: every kind including custom resources, each object's YAML, describe output and events, and Helm releases. Edit an object's YAML, review what the cluster would change as a diff, then apply it, or delete it. ([0eb921a](https://github.com/IEvangelist/quayside/commit/0eb921a))
- Insights point out Kubernetes containers that keep crashing, run out of memory, can't pull their image or can't be scheduled. ([#29](https://github.com/IEvangelist/quayside/issues/29), [ccf84fe](https://github.com/IEvangelist/quayside/commit/ccf84fe))
- Pods' ports can be forwarded to this PC from a Kubernetes app's Workloads tab, not only Services' ports, and agents can scale a Deployment or StatefulSet with the MCP server's new `scale_workload` tool, after you allow it. ([#29](https://github.com/IEvangelist/quayside/issues/29), [ccf84fe](https://github.com/IEvangelist/quayside/commit/ccf84fe))

### More of Compose

Quayside applies much more of the Compose file. ([6692a41](https://github.com/IEvangelist/quayside/commit/6692a41))

- Quayside merges `compose.override.yaml` and the files `COMPOSE_FILE` names, and follows `include:` and `extends:`.
- The **Profiles** button on an app's page turns Compose profiles on and off, and Quayside remembers the choice.
- Secrets and configs are readable inside containers, `scale` and `deploy.replicas` start that many containers, and `pull_policy`, `post_start` and `pre_stop` hooks, `extra_hosts`, `dns`, `cap_add`, `ulimits`, `stop_grace_period`, `shm_size`, `gpus` and `platform` all apply. A dependency with `restart: true` recreates the services that depend on it.
- An app's checks point out settings the engine can't apply, such as `privileged` on WSL Containers, and replicas that would share a host port.

### Images and their packages

- Comparing a registry image shows its packages without pulling it, from the SBOM its registry holds, such as the one Docker's official images carry. ([#28](https://github.com/IEvangelist/quayside/issues/28), [3815313](https://github.com/IEvangelist/quayside/commit/3815313))
- Trivy scans read the image's saved SBOM once its packages are listed, as Grype scans do, and find the same vulnerabilities as scanning the image on Debian, Ubuntu and Alpine images. ([ad6566c](https://github.com/IEvangelist/quayside/commit/ad6566c))
- Explore reads every page of a registry's referrers, shows a reproducible build's 1970 date as *Not recorded*, and says plainly that signatures aren't verified. ([3815313](https://github.com/IEvangelist/quayside/commit/3815313))
- Long text files changed in several places diff line by line in Compare, instead of showing as removed and added whole, and **Open in** on a changed file uses the diff tool you set for `git difftool`, or VS Code. ([3815313](https://github.com/IEvangelist/quayside/commit/3815313))
- A build's Efficiency card warns when the image scores under 90%, where Dive's CI check fails. ([3815313](https://github.com/IEvangelist/quayside/commit/3815313))
- Reading a Podman image's layers uses `podman save --uncompressed`, so Podman no longer gzips each layer only for Quayside to unzip it. ([1fe166c](https://github.com/IEvangelist/quayside/commit/1fe166c))

### macOS and Linux

The Linux build now passes Quayside's live engine tests against Docker Engine and rootless Podman. ([#10](https://github.com/IEvangelist/quayside/issues/10))

- On macOS, a stopped Colima VM or Docker Desktop, OrbStack or Rancher Desktop app behind the current Docker context shows **Start**, which runs `colima start` or opens the app and waits for its engine. ([a86ed34](https://github.com/IEvangelist/quayside/commit/a86ed34))
- On macOS, the slow-bind check notes heavy folders (such as `node_modules`) bound from the Mac, since every engine there runs in a VM. ([a86ed34](https://github.com/IEvangelist/quayside/commit/a86ed34))
- **Use the system title bar** in Settings > Appearance on Linux lets the desktop draw the title bar and window buttons. ([a86ed34](https://github.com/IEvangelist/quayside/commit/a86ed34))
- Settings, the AI page and the Run dialog name the right tray area, credential store and example folder on macOS and Linux. ([a86ed34](https://github.com/IEvangelist/quayside/commit/a86ed34))
- On Linux, Settings shows Podman's version as the engine's, since Podman without a machine reports no server, so update advice works there. ([3fb0186](https://github.com/IEvangelist/quayside/commit/3fb0186))
- Connecting a container to a network on rootless Podman says why it can't (the container is on pasta or slirp4netns networking) and to recreate it on that network, instead of Podman's "invalid network mode". ([3fb0186](https://github.com/IEvangelist/quayside/commit/3fb0186))

### AI

- Test Connection reports a problem when the chosen model isn't on the server. With Foundry Local it lists the downloaded models and names the id to use when given an alias, and it finds Foundry Local 0.14's port (`foundry server status`). ([#18](https://github.com/IEvangelist/quayside/issues/18), [b791099](https://github.com/IEvangelist/quayside/commit/b791099))
- **Diagnose** on a UDP trace tells the AI the trace was over UDP. ([#30](https://github.com/IEvangelist/quayside/issues/30), [537958c](https://github.com/IEvangelist/quayside/commit/537958c))

### Disk space

- An insight warns when the drive holding the engine's data or Quayside's is nearly full (under 5 GB, or under 5% of a big drive). A full drive stops the engine's disk from growing, which shows up only as read-only file system errors from inside its VM. ([#27](https://github.com/IEvangelist/quayside/issues/27), [537958c](https://github.com/IEvangelist/quayside/commit/537958c))
- Moving WSL Containers' data to another folder works. Quayside wrote the folder in a form WSL Containers couldn't read, so it kept using the old folder, and Quayside now checks that it started from the new one. ([bb7cf3f](https://github.com/IEvangelist/quayside/commit/bb7cf3f))

### Accessibility

- Text size goes up to 150% and 200%. ([#31](https://github.com/IEvangelist/quayside/issues/31), [537958c](https://github.com/IEvangelist/quayside/commit/537958c))
- Logs are a tree grid for screen readers: each line says whether its details are open, and <kbd>→</kbd> and <kbd>←</kbd> open and close them. ([#31](https://github.com/IEvangelist/quayside/issues/31), [537958c](https://github.com/IEvangelist/quayside/commit/537958c))
- A tab with nothing to click in it shows a focus ring when it has keyboard focus. ([ccf84fe](https://github.com/IEvangelist/quayside/commit/ccf84fe))

### Other fixes

- Toasts sit above the selection bar on Containers and Images instead of covering it, and their timer pauses while you hover or focus them. ([#33](https://github.com/IEvangelist/quayside/pull/33))
- Event streams and other long-running engine commands no longer keep running after Quayside quits or crashes. ([6edb967](https://github.com/IEvangelist/quayside/commit/6edb967))
- After Windows drops file events, watch's full re-sync deletes folders emptied meanwhile, not only the files that were in them. ([#30](https://github.com/IEvangelist/quayside/issues/30), [537958c](https://github.com/IEvangelist/quayside/commit/537958c))
- An app's network checks count its `expose:` ports, so a service reached on an exposed port isn't flagged as listening elsewhere. ([#30](https://github.com/IEvangelist/quayside/issues/30), [537958c](https://github.com/IEvangelist/quayside/commit/537958c))
- A file named `container.dockerfile` is labeled Dockerfile in the file browser. ([#34](https://github.com/IEvangelist/quayside/pull/34))

## [0.3.1] - 2026-12-20

Quayside 0.3.1 signs you in to cloud registries with the CLI you already use, and adds a page that shows what works on each engine.

### Registry sign-in

- Sign in to GitHub, Azure, AWS and Google registries without typing a password. **Sign In with GitHub CLI** (or the Azure, AWS or Google Cloud CLI) gets a token from the account that CLI is signed in to and hands it to the engine. Settings shows which CLI each sign-in came from, and Azure, AWS and Google sign-ins have **Sign In Again** for when their token expires. Other registries still take a user name and token, and for Docker Hub and GitHub the dialog links to the page that creates one. ([6111a7f](https://github.com/IEvangelist/quayside/commit/6111a7f))

### Engine compatibility

- A new Compatibility page in the app shows what works on WSL Containers, Docker Engine and Podman, with the engine you're using highlighted and how each workflow was checked. Open it from Diagnostics, the command palette or Settings > About. ([e826e5a](https://github.com/IEvangelist/quayside/commit/e826e5a))
- WSL Containers 3.1 passed the full live test suite, so the matrix now lists it as verified for build targets and secrets, version checks and changes made with its own CLI. ([e826e5a](https://github.com/IEvangelist/quayside/commit/e826e5a))

### Changed

- On macOS and Linux, Settings and the command palette name your OS instead of Windows: **macOS notifications** or **Linux notifications**, and **Match macOS Theme** or **Match Linux Theme**.
- In compact density, the accent wash at the top of Settings > About reaches the card's top edge and corners again.

## [0.3.0] - 2026-12-20

Quayside 0.3.0 looks beyond the containers on your PC. Kubernetes apps show up in the same list as your Compose apps, an image can be scored, compared and read from its registry without pulling it, and the first macOS and Linux builds are out as previews. Running every workflow on every engine and a long accessibility pass found most of the fixes below.

### Kubernetes apps beside your Compose apps

Pick a kubectl context (and a namespace, or all of them) with the new **Kubernetes** button on the Apps page, and the apps on that cluster join the list, marked *Kubernetes*. ([#9](https://github.com/IEvangelist/quayside/issues/9), [982064e](https://github.com/IEvangelist/quayside/commit/982064e))

- Workloads are grouped by their `app.kubernetes.io/part-of` or `instance` label or their Helm release. Each app page has the graph, roles and merged logs a Compose app has: init containers and Jobs as steps that run first, native and extra containers as sidecars, plus pods, Services, claims and Warning events.
- When an app isn't up, its page says why: an image that can't be pulled, a crash loop with its exit code, a container killed for memory, a pod no node can take, or a failing probe.
- Restart an app or one workload, scale a Deployment or StatefulSet, delete a workload or the app, and apply a manifest or a folder of them, each as a job in Activity. Open a container's logs or a shell in it, and forward a Service's port with **Forward to This PC**. **Diagnose** works on Kubernetes apps too.
- Quayside asks the cluster what your account may do and turns off the rest with the reason. It uses the kubectl on your PATH and never changes your kubeconfig; without kubectl it says Kubernetes isn't set up and what's missing. kind and k3d clusters are tested, and terminals open in any namespace. ([#11](https://github.com/IEvangelist/quayside/issues/11), [71869b6](https://github.com/IEvangelist/quayside/commit/71869b6))
- Agents see these apps: the `list_apps` MCP tool returns ids like `k8s/shop/web`, and `get_app`, `get_logs`, `restart_app`, `restart_service` and `remove_app` take them.

### Images, inside and out

An image's page now answers how well it was built, what's installed in it and how it differs from another image, and most of it works on a registry tag before you pull.

- The Efficiency tab scores an image the way [Dive](https://github.com/wagoodman/dive) does, with the same numbers, and shows the wasted space: files written in one layer and changed or deleted in a later one. It lists the largest files, folders and layers, and suggests fixes tied to what it found, like cleaning package caches in the same `RUN`, a multi-stage build when compilers ship in the final image, or `.dockerignore` lines for `.git`, `node_modules` or `.env` files. A finished build shows its score next to the previous build of the same tag, and agents get the `image_efficiency` tool, which **Optimize Dockerfile** uses. ([#4](https://github.com/IEvangelist/quayside/issues/4), [7511e86](https://github.com/IEvangelist/quayside/commit/7511e86))
- On an Explore tag, **View Manifest** shows the index, each platform's manifest and its config as highlighted JSON, checked against its digest. The Referrers tab lists signatures, SBOMs and attestations and decodes in-toto statements. Explore's Tags tab fills in the size and build date that GitHub's and Microsoft's registries leave out, and agents can read all of it with `get_registry_manifest`. ([#6](https://github.com/IEvangelist/quayside/issues/6), [23c55ac](https://github.com/IEvangelist/quayside/commit/23c55ac))
- The Packages tab lists an image's OS release, OS packages and language packages (npm, pip, NuGet, Go modules, Cargo, Maven and more) with versions, licenses and the layer each came from, read with Syft. **Export SBOM** saves CycloneDX or SPDX JSON, Grype scans reuse the saved SBOM, and agents get `get_image_packages`. ([#7](https://github.com/IEvangelist/quayside/issues/7), [427660f](https://github.com/IEvangelist/quayside/commit/427660f))
- Put two tags, builds or digests side by side with **Compare With...**, local or straight from a registry: settings first, then packages added, removed or at another version, shared and changed layers, and every file that changed, with a line-by-line diff for text files. A finished build has **Compare with Previous Build**, and agents get `compare_images`. ([#5](https://github.com/IEvangelist/quayside/issues/5), [9552fb1](https://github.com/IEvangelist/quayside/commit/9552fb1), [9805f35](https://github.com/IEvangelist/quayside/commit/9805f35))
- In the Layers tab, the history icon (or H) shows every layer that added, changed or deleted a file, with the build step behind it. The **...** menu opens the image in [Dive](https://github.com/wagoodman/dive) or [Dredge](https://github.com/mthalman/dredge) in Quayside's terminal, downloaded and checksum-checked if you don't have them. Reading an image's files a second time is now as quick as the first, or quicker. ([#8](https://github.com/IEvangelist/quayside/issues/8), [65f2c65](https://github.com/IEvangelist/quayside/commit/65f2c65))

### Networking checks before the first start

- An app's Checks tab reads its compose file for settings that point at `localhost`, names a service can't reach from its networks, published ports the image doesn't listen on, and Traefik labels that don't add up, before anything runs. Caddyfiles join nginx: `reverse_proxy` and `php_fastcgi` upstreams on `localhost`, on another network or on the wrong port are flagged.
- Trace `dns:53/udp`, or any DNS server on port 53, and Quayside sends a real DNS query from the source and reports whether the server answered. On other UDP ports it checks that something is listening.
- A trace now runs as a job in Activity, so switching tabs or pages no longer loses it; **View Trace** opens it again. ([#20](https://github.com/IEvangelist/quayside/issues/20), [d1f1fb8](https://github.com/IEvangelist/quayside/commit/d1f1fb8))

### Builds, Watch and engines

- The Build dialog passes secret files to `RUN --mount=type=secret` (Quayside keeps the path, never the contents) and builds for another platform, like `linux/arm64`. Podman for Windows can't pass build secrets yet and WSL Containers builds for this PC's platform only, and the dialog says so. ([#26](https://github.com/IEvangelist/quayside/issues/26), [3323639](https://github.com/IEvangelist/quayside/commit/3323639))
- Multi-stage builds show every step. On Docker Engine a Dockerfile with named stages showed no steps, and on Podman steps from different stages overwrote each other. Each step now shows its stage, and steps already built show as cached. ([#12](https://github.com/IEvangelist/quayside/issues/12), [b88ffb7](https://github.com/IEvangelist/quayside/commit/b88ffb7))
- A running build's log streams onto the Builds page as the build prints it. **Start Watching** and **Stop Watching** are in the command palette for the app on screen, and Watch now removes files you deleted even when Windows drops events during a burst of changes, like switching Git branches. ([#19](https://github.com/IEvangelist/quayside/issues/19), [d35f244](https://github.com/IEvangelist/quayside/commit/d35f244))
- When a WSL plug-in stops WSL Containers, the engine list names the plug-in and the cause. If it's the Microsoft Defender for Endpoint plug-in failing on a PC name outside ASCII (like one with an em dash), **Rename This PC...** picks the closest ASCII name and **Restart Windows** finishes the job. Other plug-in failures get **Repair Plug-in**. ([71ce72c](https://github.com/IEvangelist/quayside/commit/71ce72c))

### AI answers you can account for

- When the provider reports it, a line under each answer says how many tokens it took ("1.2k tokens in, 340 out") and, with GitHub Copilot, what it charged in AI credits. Diagnostics lists the tokens per turn.
- A local model that can't call tools, isn't downloaded or has no server running gets a message saying which and what to do, such as "Get it with `ollama pull llama3.2`", right away instead of after half a minute of retries.
- A full Azure OpenAI deployment URL, `api-version` and all, works as pasted. When an update brings a newer Copilot runtime, the old one is removed once the new one is verified. ([#18](https://github.com/IEvangelist/quayside/issues/18), [0fe8bd3](https://github.com/IEvangelist/quayside/commit/0fe8bd3))

### macOS and Linux previews

Quayside now builds for macOS (a universal DMG) and Linux (AppImage, deb and rpm), with updates for each. On macOS it finds Docker Engine through your Docker contexts (Colima, OrbStack, Lima or a remote host) and Podman through its machine; on Linux it uses dockerd, rootful or rootless, and Podman without a machine. The window uses macOS's traffic lights, shortcuts show ⌘, AI keys go in the Keychain or the Secret Service, and files you open from a container open as text when they could run. These are previews: the Linux build passes the same tests as Windows, neither has been tried end to end yet, and the macOS app isn't signed or notarized. ([#10](https://github.com/IEvangelist/quayside/issues/10), [e22fda4](https://github.com/IEvangelist/quayside/commit/e22fda4))

### Accessibility

A pass over everything added since 0.1.2, at large text sizes, narrow windows and Windows contrast themes, and with a screen reader. ([#17](https://github.com/IEvangelist/quayside/issues/17), [ba9de5c](https://github.com/IEvangelist/quayside/commit/ba9de5c), [b19d2d7](https://github.com/IEvangelist/quayside/commit/b19d2d7))

- Build steps, layer lists, Storage rows, app group headers, the sidebar, Compare's file list and the Packages tab reflow or scroll at large text sizes instead of overlapping or cutting off buttons. Ask Quayside lays over the page when there's no room beside it.
- Focus shows in contrast themes everywhere, including the app graph, network map, layer list and file trees, and keyboard focus no longer lands under a notification.
- Screen readers hear less noise: the log line count no longer speaks on every new line, F8 says which error it landed on ("Error 3 of 7: checkout failed"), and a trace's verdict is announced once. Engine cards, file history rows and insight marks are named with the words they show, so voice control can reach them.
- Dockerfile comments and step keywords meet WCAG contrast in the light theme, links inside insights are underlined, and long image, build, volume and network names show in full when you point at them.

### Other fixes

- Opening an app's page right after an agent or another tool started it no longer says "This app isn't here anymore". ([#21](https://github.com/IEvangelist/quayside/issues/21))
- A container's Stats charts take in every sample, even while another view reads live usage, and start fresh after you switch engines. ([#22](https://github.com/IEvangelist/quayside/issues/22), [3fa0cb8](https://github.com/IEvangelist/quayside/commit/3fa0cb8))
- Escape closes the Pull dialog while you're typing in it. ([697ef2f](https://github.com/IEvangelist/quayside/commit/697ef2f))
- The file permission labels in a container's or volume's Files tab show the pointer, like every other control, and Storage counts cache entries correctly.

### Behind the release

Every release now carries a CycloneDX SBOM per Windows architecture, and the x64 build is started and checked page by page before the release goes public. ([#14](https://github.com/IEvangelist/quayside/issues/14), [#15](https://github.com/IEvangelist/quayside/issues/15))

## [0.2.1] - 2026-12-20

Quayside 0.2.1 is about moving: your apps and data to another engine, and an engine's data to another drive. Docker Engine and Podman also get the same end-to-end testing WSL Containers has had since the start.

### Move to another engine

Bring apps, containers, volumes and images from Docker Desktop, Docker Engine, Podman or WSL Containers to another engine from Settings > Engines > Move. Volumes and images an app or container uses come along, databases keep their data, and standalone containers come back with their ports, environment, mounts and restart policy. Nothing is deleted from the engine you moved from; what moved is only stopped there. ([#24](https://github.com/IEvangelist/quayside/issues/24), [5d4b665](https://github.com/IEvangelist/quayside/commit/5d4b665))

### Choose where data lives

Storage > Where data lives shows the folder and drive Quayside and each engine keep their data on, how much each takes and how much room each drive has left, and moves any of them to another folder. WSL Containers' session disks, Docker Engine's WSL distro and Podman's machine move with their images, containers and volumes, and the engine starts again from the new folder. Quayside's build history, scanners, AI runtime, downloads and layer cache can move too, and come back with **Use Default Folder**. A Docker Engine hosted elsewhere, like Docker Desktop's, says where to change it instead. ([94a45fe](https://github.com/IEvangelist/quayside/commit/94a45fe))

### Engines you can install, update and rely on

- Docker Engine and Podman are now tested end to end, every workflow. That testing fixed pushing to a registry on your PC with Podman, Podman pulling its helper images again, changing a restart policy on Podman 5.1 and later without recreating the container, and recognizing a rejected registry token on every engine. ([#13](https://github.com/IEvangelist/quayside/issues/13), [e70b832](https://github.com/IEvangelist/quayside/commit/e70b832))
- Settings > Engines shows each engine's version (and its daemon's or machine's, when they differ), checks for new releases once a day and tells you once when one is out. Podman updates with its own installer, checked against its published checksums; Docker Engine installs and updates inside a WSL distro; WSL Containers updates with WSL.
- Docker Engine in WSL keeps running while it's your engine, including while Quayside restarts or updates. A stopped distro shows a Start button instead of reading as missing.
- New Podman machines are rootful, so memory and CPU limits and memory stats work on WSL. An existing machine can switch with the Rootful switch in Settings > Engine resources, which also shows Podman's `DOCKER_HOST` for Docker tools.
- An engine that answers its version but can't run anything (like WSL Containers stopped by a broken Microsoft Defender for Endpoint plug-in) shows as Not responding with the engine's own error, instead of retrying forever, and the banner offers **Choose Another Engine**. ([f3b6f86](https://github.com/IEvangelist/quayside/commit/f3b6f86))

## [0.2.0] - 2026-12-20

Quayside 0.2.0 moves the assistant from explaining problems to fixing them. **Diagnose** and **Fix with AI** investigate with Quayside's own tools and propose changes you approve, Ask Quayside takes a question from any page, and Insights point out problems before you go looking. ([ae1ca97](https://github.com/IEvangelist/quayside/commit/ae1ca97))

### Diagnose and fix with AI

- Once a provider is set up, **Diagnose** (on failed jobs, troubled containers and apps, and failed traces) and **Fix with AI** start right away. The assistant reads logs, inspects containers, checks memory and CPU, reads the app's compose file and Dockerfiles, runs the app's checks and looks at builds and scan reports, showing each step in plain words.
- Anything that changes something (restarting, rebuilding, removing, or editing a compose file or Dockerfile) appears as a card with exactly what will happen, including the diff, and waits for **Approve**. After a change the assistant checks again and tells you whether it worked.
- Ask follow-ups in the same panel, stop at any time, and open **What was sent** to see the facts the model saw and how many secrets were hidden. Showing each request before sending is now off by default and is a setting on the AI page.
- On a build, **Optimize Dockerfile** proposes a smaller, better-cached Dockerfile and .dockerignore, rebuilds and reports the size before and after. **Harden This App** adds health checks, restart policies, limits, pinned images and start-order conditions to the compose file. **Free Up Space** on Storage lists what's safe to delete with the evidence, and **Why Is It Slow?** on a container's Stats tab compares its use with its limits.

### Ask Quayside from anywhere

Press Ctrl+J, select the sparkle next to search, use the field on the AI page, or type a question in the command palette. The conversation stays in a panel beside the page while you move around, and each question carries the page and the container, app, image, volume, network or build in view, so "Why is this slow?" or "Free up 10 GB" needs nothing more.

### Insights

Quayside notices problems on this PC from data it already reads: restart loops, crashes, out-of-memory kills and failing health checks; memory near its limit or growing, and CPU maxed out; space you can get back; images with fixable vulnerabilities; apps whose checks fail; unpinned `latest` images; and port conflicts. Each insight shows the evidence and a recommendation and offers the app's own fix (like Clear Cache or Restart) even with AI off. Dismiss or snooze one for a day. Problems show as a count on AI in the sidebar and a mark on the row they're about.

### More for agents

- New MCP tools: `get_container_stats`, `get_disk_usage`, `get_image_history`, `list_builds`, `get_build`, `list_app_files` and `read_app_file` answer right away; `restart_service`, `rebuild_service` and `rebuild_image` ask first; `edit_app_file`, `remove_image`, `remove_volume` and `prune_build_cache` ask every time.
- File tools only reach an app's or build's compose files, Dockerfiles, `.dockerignore` and `.env` files inside its own folders. `.env` values are always hidden and can't be edited, and an edit's diff always shows every value the model wrote.

### A faster command palette

Opening and closing the palette no longer re-renders the page underneath, and each keystroke paints before the list filters. On a slow or busy PC it opens about twice as fast and closes up to three times as fast.

## [0.1.2] - 2026-12-19

Quayside 0.1.2 brings AI and agents in, on your terms: AI stays off until you choose a provider, and agents ask before they change anything. Alongside it come Watch, logs that parse themselves, network traces and an image layer browser.

### AI and agents

- The new AI page (Ctrl+I) says whether AI is ready and with which provider and model, and lists everything Quayside could explain right now, each with its Explain button. Your last 20 answers stay there. ([a538aa8](https://github.com/IEvangelist/quayside/commit/a538aa8))
- Choose GitHub Copilot, an OpenAI-compatible endpoint (OpenAI, Azure OpenAI, Microsoft Foundry) or a model on this PC (Ollama, Foundry Local), and quiet buttons appear next to the facts they explain: failed pulls, builds and app actions, containers that crashed or fail their health check, error lines in logs, vulnerabilities, failed traces, and an app's checks, where **Suggest a Fix** shows the compose change as a diff. You see exactly what will be sent before it goes, with secrets already hidden, and keys stay in Windows Credential Manager. ([673cbd2](https://github.com/IEvangelist/quayside/commit/673cbd2))
- Turn on the MCP server and GitHub Copilot (in VS Code or the CLI), Claude or any MCP client can list containers, images and apps, read logs, run checks and read scan reports. Starting, stopping, removing, pulling or scanning asks you first, naming the agent and exactly what will happen; removing anything asks every time. Nothing listens on the network, and every agent call is listed on the AI page. ([673cbd2](https://github.com/IEvangelist/quayside/commit/673cbd2))

### Watch and rebuild

Apps with `develop.watch` rules get a Watch switch. While it's on, Quayside copies what you save into the running containers, restarts them or runs a command when a rule says to, and rebuilds the image when files like package.json change, on WSL Containers too. The app's Watch tab lists the rules and everything Watch did. No rules yet? **Add Watch Rules** suggests them from each Dockerfile and adds them to the compose file, comments and all. ([fa767ce](https://github.com/IEvangelist/quayside/commit/fa767ce))

### Logs and networking

- JSON, logfmt, syslog and systemd lines (pino, Serilog, ECS, slog, .NET, OpenTelemetry, journald and more) show their level and message, with fields you can open and filter by. Colors come through, stack traces fold into their entry, and F8 jumps to the next error.
- Trace a request from one container to another: Quayside checks the name, the networks they share, what the target listens on, the connection and the HTTP response, and says in one sentence what's wrong and how to fix it. It also spots common mistakes on its own, like a service using `localhost` to reach another one. ([e32f649](https://github.com/IEvangelist/quayside/commit/e32f649))

### Apps and images

- Apps understand init and sidecar containers. A one-time step others wait on (like a database migration) shows as Completed or Failed with its exit code, and a service sharing another's network sits under it in the graph.
- Before an app starts, Quayside checks it for missing variables and env files, bind mounts that don't exist, ports already taken, images built for another processor and undefined secrets, networks and volumes. The app's Checks tab lists everything with a fix to copy.
- The Storage tab on apps and containers lists every folder, volume and in-memory mount with the path it lands on and who else mounts it.
- The Layers tab shows every build step with its size and the files each layer adds, changes and removes. Remote images work too: **Browse Files** on an Explore tag reads the registry directly, downloading only the layers you open. ([a6669b8](https://github.com/IEvangelist/quayside/commit/a6669b8))

### Lighter and steadier

- Far fewer engine calls when idle, nothing polled while the window is in the tray or minimized, and a faster start. ([72f6e32](https://github.com/IEvangelist/quayside/commit/72f6e32))
- Release builds no longer block some colors and styles, and the About card's accent stays inside its corner. ([bd8a76b](https://github.com/IEvangelist/quayside/commit/bd8a76b))
- Tables keep names, port links and times whole: when space runs short, long image names shorten first and less important columns step aside. ([2cd7844](https://github.com/IEvangelist/quayside/commit/2cd7844))
- Opening a file from an image, container or volume shows it rather than running it: scripts and programs open in Notepad, and Windows treats every copy as a download.
- Code you can copy (agent setup, fixes, watch rules) is highlighted, and the Quayside name and logo stay bright when the window isn't focused.

## [0.1.1] - 2026-12-18

A fix release for starting Quayside twice. ([c345c35](https://github.com/IEvangelist/quayside/commit/c345c35))

- Opening Quayside while it's already running (say, hidden in the tray) brings the open window forward instead of failing to start.
- If Quayside ever can't keep running, it tells you why instead of disappearing.

## [0.1.0] - 2026-12-18

The first release: a desktop app for containers on Windows that works with whichever engine you have.

- Run and manage containers, images, volumes and networks on WSL Containers, Docker Engine or Podman.
- Compose apps with a dependency graph, logs and one-click start, stop and apply.
- Build images from a Dockerfile or folder, with live steps and history.
- Scan images for vulnerabilities with Trivy or Grype.
- Publish Aspire apps to Docker Compose and run them here.
- Updates itself: automatically, when you're told, or only when you check, on the Stable or Preview channel.
