# Accessibility

The release gate is WCAG 2.2 AA everywhere: keyboard, Narrator, Windows contrast themes, text at 200%, and every layout from the minimum window (960×640) to ultrawide. This page is the procedure for checking it and the latest results. The user-facing summary is `website/content/docs/accessibility.md`, and the conformance report, which answers each WCAG 2.2 Level A and AA criterion in the VPAT® 2.5 format from the evidence here, is `website/content/docs/accessibility-conformance.md`.

## Checking

`pnpm a11y:demo` runs axe's rules for WCAG 2.0, 2.1 and 2.2 at levels A and AA, plus Quayside's own rules; `pnpm a11y` runs axe alone against the running app, without the WCAG 2.1 Level A rules. Against the demo, axe leaves out React Aria's hidden live region: when a button that announced a pending action goes away, the announcements left there still point at it for 7 seconds after a screen reader has read them, and axe would count each one as an image without a name. Both report axe's violations only, not the results axe leaves for a person to check.

```powershell
# Against the web demo: the real UI over mocked IPC (demo/fixtures). No app needed.
pnpm demo:build
pnpm a11y:demo                                      # serves dist-demo itself
pnpm a11y:demo --url http://127.0.0.1:4600/         # or check a running `vite preview --config demo/vite.config.ts`
pnpm a11y:demo --only compare,ai --modes light,forced --shots D:\shots
pnpm a11y:demo --workers 1                          # one route at a time; the default is one fewer than the CPUs, at most 3
pnpm a11y:demo --modes light --shard 1/2            # the first half of the routes, dealt in turn, as one of CI's runners

# Against the running app, over WebView2's debugging port (see build-from-source.md)
pnpm a11y
```

`e2e/a11y-demo.mjs` drives headless Edge (or Chrome; `CHROME_PATH` overrides). It loads every route and tab fresh, in a browser context of its own that starts from what a returning user has stored, so no route sees another's state, including the steps that open things: row and **More** menus, Run, Pull and Compare With dialogs, the command palette (with nothing typed, and with **Start Watching**), the engine switcher, the shortcuts sheet, an image's file history popover (H on a tree row) and Dive/Dredge menu, a network trace and its Activity job, the AI page's request preview, a streamed answer and an approval card with a diff (the demo's `?scenario=approval`), the MCP confirmation, and Ask Quayside (Ctrl+J) before and after a question. Each route runs in seven modes:

| Mode | Window | Checks |
|---|---|---|
| `light` | 1280×800 | axe, pointer cursor, focus ring and Focus Not Obscured on a Tab walk, overlap, content cut off by the window, spill |
| `dark` | 1280×800 | axe (contrast) |
| `forced` | 1280×800, `forced-colors: active` | focus ring on a Tab walk with shadows dropped, controls drawn only by their background |
| `reduced` | 1280×800, `prefers-reduced-motion` | anything still animating |
| `text200` | 1920×1080, root font size 200% | overlap, content cut off by the window, spill, tables |
| `narrow` | 960×640, compact density | axe, overlap, content cut off by the window, spill, tables |
| `pseudo` | 960×640, compact density, the pseudo-locale | overlap, content cut off by the window, spill, tables, with every message from the catalog accented and about a third longer ([localization.md](localization.md#the-pseudo-locale)) |

Text at 200% sets the root font size, which is what Quayside's own **Text size** setting changes, so every `rem` (type, spacing, controls, column minimums) scales as it would.

The demo's `?scenario=long` gives the engines, a container, its Compose project, image, volume and network names, paths and versions far longer than usual. The `long-*` routes visit the pages that show them, because a layout that holds for `shop-web-1` can still break for a real registry path (#93).

The rules beyond axe:

- **Pointer:** every element with a click handler, and every button, link, tab, menu item, option, switch, checkbox, radio or tree item, has `cursor: pointer` (or an I-beam where a click starts typing), and no child resets it. Disabled controls and rows that do nothing (an empty folder) are skipped.
- **Focus:** Tab through each page from the main pane; each stop must show an outline or ring (in forced colors, an outline, since shadows are dropped) and be at least partly visible. A ring counts only when at least two of its sides show once every parent that clips its overflow, and the window, have cut it, and a finding names the parent that cut it off. Before it walks, the audit runs this check on the pages in `e2e/a11y-selftest.mjs`, each built to pass or fail in a known way, such as a link in a box of its own size that clips it, and stops if the check judges one wrong. `node e2e/a11y-demo.mjs --self-test` runs only that, without the demo.
- **Overlap:** no two visible controls overlap, and no line of text overlaps another line or a control, measured as drawn and cut to whatever clips it. Allowed: a field's own adornments, content scrolling under a sticky header, and drawers, popovers and toasts laid over the page.
- **Cut off:** nothing runs past the window edge without a scrollable ancestor.
- **Spill:** no text or control runs out the side of a box that neither scrolls nor clips it. This is what a grid track or flex item sized to its longest word does. Quiet buttons that hang into the gutter by a negative margin are allowed that much. No open dialog scrolls sideways either: each `.modal` and its body are exactly as wide as what they hold.
- **Tables:** in every table cell, chips and badges (tags, ports, endpoints, lamps) show whole; links and names may truncate only with an ellipsis and their full text on hover. This is the `keep` column rule in `src/lib/columns.ts` at narrow widths and large text.

Results go to `e2e/_a11y/report.json` (ignored by git), with an ARIA snapshot and the live regions of the log viewer, layer tree, file history, trace, AI answer, approval card and Ask dock, for the screen reader review. The script exits 1 on any finding (`--report-only` always exits 0). CI's `a11y` job runs it on every change to the app's UI or the demo, in two to four jobs per mode that each take a share of the routes (`--shard 1/4` to `--shard 4/4` for light, the slowest), and keeps the report and screenshots of a job that fails.

### Screen readers

Narrator can't be scripted here, so its review is the ARIA snapshots above plus reading the code. What to listen for when checking by hand:

- **Logs:** the log is a `treegrid` (a `log` while it's empty) with `aria-live="off"`, so streaming lines aren't read. Arrows move row by row; a row is named by its source, level and message (`aria-labelledby`) and carries `aria-expanded` when it has details. F8 and Shift+F8 update a polite status with the error's position and message. Line counts aren't live.
- **Trace:** one hidden polite status reads each step as it finishes, then the verdict; the verdict banner itself is quiet (`Banner quiet`) so it isn't read twice.
- **Layer tree:** `role="tree"` with `aria-activedescendant`, levels, set sizes and expanded state; each item reads its name, change and size. H opens the history; its rows read "Layer 8: Added. … RUN …".
- **AI answers:** the answer streams into a polite region that's `aria-busy` until it's complete, then a status says "the answer is ready". Steps read their state in words ("done", "waiting for you").
- **Approval cards:** a labelled, described group that takes focus when it appears; Deny comes first and Approve is disabled for 800 ms. A status says the assistant is waiting.
- **Ask dock:** a labelled `complementary` region; focus moves to its field on open and back on close, and Esc closes it. Its resize edge is a focusable `separator` with its width as the value, and the arrow keys resize it. In full screen the sidebar and the page are `inert`.

## Manual passes

The conformance report answers Partially Supports wherever a criterion needs a pass the repository doesn't record. These passes settle them:

| Pass | Criteria |
|---|---|
| Screen readers | 1.1.1, 1.3.1, 1.3.2, 4.1.2, 4.1.3 |
| Keyboard only | 2.1.1, 2.1.2, 2.4.3, 2.4.7, 2.4.11 |
| Contrast, spacing and size | 1.4.3, 1.4.4, 1.4.11, 1.4.12, 2.5.8 |
| Content | 2.4.4, 2.4.5, 2.4.6, 2.5.3, 3.2.2, 3.2.4, 3.3.3, 3.3.4 |
| Processes | 3.3.7 |

Run them on a release build. Note the date, the Quayside version and each tool's version under Results, file what fails with the **Accessibility barrier** issue form, and update the report's rows with what the pass found.

### Screen readers

Use each with the app on its own OS:

- [ ] NVDA on Windows 11
- [ ] JAWS on Windows 11
- [ ] Narrator on Windows 11
- [ ] VoiceOver on macOS, in the preview build
- [ ] Orca on Linux, in the preview build

In each one:

- [ ] Every page reads its heading, landmarks and controls with their names, roles and states: icon-only buttons, lamps (shape and word), tables, the layer tree, and the log's rows with their expanded state.
- [ ] Reading a page from top to bottom follows the screen, in dialogs and the Ask dock too.
- [ ] Graph nodes read their state and connections ("starts after db"), and the Networks map's nodes read their networks.
- [ ] Each status message is read once, without moving focus: F8 and Shift+F8 in a log, a trace's verdict, "the answer is ready" after an AI answer and in Ask Quayside, the approval card's waiting status, an image's layer totals, a list's refresh status and toasts. Streaming log lines and answers stay quiet.
- [ ] A field with an error reads the error with it.
- [ ] The approval card and the MCP confirmation read who's asking and what will change, with Deny first.

### Keyboard only

- [ ] Every function on every page works from the keyboard alone, including a graph node's menu (Shift+F10), a column's width and the Ask dock's width.
- [ ] F6 leaves a container's terminal and the debug shell, and focus can leave every code editor.
- [ ] Tab order follows the layout on every page and in every dialog, and focus goes back to what opened a dialog, menu, popover or the Ask dock when it closes.
- [ ] Every Tab stop shows a focus indicator and stays at least partly in view, past the 30 stops the audit walks and inside open dialogs, menus, popovers and the Ask dock.

### Contrast, spacing and size

- [ ] Text in every palette and accent, light and dark, is at least 4.5:1, or 3:1 when large, including text axe can't measure, such as text over a gradient. The audit checks the default palette and accent only.
- [ ] Control borders, focus rings, lamps and chart lines are at least 3:1 against their backgrounds in every palette, light and dark.
- [ ] With line height 1.5, paragraph spacing 2, letter spacing 0.12 and word spacing 0.16 times the font size (a user style sheet in the demo), no text is cut off or overlaps.
- [ ] At **Text size** 110%, 120%, 150% and 200%, in the minimum window and a 1366×768 one, nothing is cut off, overlapping or out of reach. The audit checks 200% at 1920×1080 only.
- [ ] In compact density at 90% text, every pointer target is at least 24×24 pixels or has the spacing to make up for it.

### Content

- [ ] Every link says where it goes, read with its sentence or row.
- [ ] Every page has two ways to reach it, such as the sidebar, the command palette or a link from another page, detail pages included.
- [ ] Every heading and label says what its section or control is for.
- [ ] Every control's name contains its visible text, beyond the controls axe checks.
- [ ] No field, switch or list opens a window, moves focus or changes page on its own without saying so first.
- [ ] The same function has the same name and icon wherever it appears.
- [ ] Every error message says how to fix the input when Quayside knows.
- [ ] Every removal of data you stored, such as a saved log query, asks first or can be undone.

### Processes

- [ ] New Sandbox and its review, Containerize, Move to Another Engine and the setup checklists don't ask again for anything entered earlier in the same process, or they offer it to pick.

## Results: 0.12.0, December 2026

All 535 routes and states pass in all seven modes: CI run [52609735114](https://github.com/IEvangelist/quayside/actions/runs/52609735114) on `main` at `6dda8da1`, the 0.12.0 release, December 29, 2026. The ARIA snapshots and live regions of 13 routes with a probe (the logs, layer tree, file history, trace, AI answer, approval card, Ask dock, insight mark and language list routes), recorded from 0.12.0 the same day, show the roles, names and live regions the screen reader notes above describe.

The [conformance report](https://ievangelist.github.io/quayside/docs/accessibility-conformance) answers WCAG 2.2 Level A and AA from that evidence. Besides the rows waiting on the manual passes, its editions for 0.12.0 and 0.12.1 found these gaps, which no audit mode catches:

- Reflow (1.4.10): the window stops at 960×640 and text size at 200%, so nothing lays out in the space of a 320 CSS pixel window.
- Page titles (2.4.2): Apps, Builds, Explore, Kubernetes, Deploy, Security and Engine compatibility are missing from the list of titles in `src/App.tsx`, so their title is only "Quayside", and detail pages name the kind of object without naming which one. Fixed after 0.12.0: every route takes its title from `src/lib/pageTitles.ts`, a detail page's starting with its object's name, and `src/test/titles.test.ts` fails on a route without one.
- Character keys (2.1.4): `?` opens the shortcuts sheet whenever focus is outside a text field and can't be turned off or remapped, and `[` and `]` in the Files tab act with focus on no control. Fixed after 0.12.0: **Single-key shortcuts** in Settings > Keyboard turns every one-key shortcut off, and `[` and `]` act only with focus in the explorer.
- Timing (2.2.1): the MCP confirmation and the approval card count as Deny after 2 minutes, and the limit can't be extended. Activity's Notifications tab keeps a toast's text but not its button. Fixed after 0.12.0: **More Time** shows with 20 seconds left and adds 2 minutes, 10 times, and the Notifications tab keeps a toast's button while it applies, then says why it's gone. Still open in 0.12.1: a removed saved log query's **Undo** lasts 10 seconds once the pointer and focus leave it, trusting Local domains' certificate authority stops waiting for the system's prompt after 3 minutes, and the "Refreshed" toast isn't kept in the Notifications tab.
- Pause (2.2.2): lists and the Stats tab's charts update in place with no way to pause them, and a terminal's blinking cursor ignores **Motion** set to **Reduce** in Quayside, following only the OS setting. Fixed after 0.12.0: **Pause Live Updates** holds them until **Resume**, with no reads meanwhile, and the cursor follows **Motion** too. Still open in 0.12.1: the time a running build, test session or Activity job has taken, "Updated … ago" beside a list's refresh button and the Recent log's times keep counting while paused.
- Hover and focus (1.4.13): `TooltipLayer` closes a tooltip on any click and on any scroll elsewhere, such as a followed log scrolling, while hover or focus is still on its control. Fixed after 0.12.0: a tooltip stays while the pointer is on its control or on it, or focus is on its control, and closes on Esc, on a click on its control, or once both have left.
- Language (3.1.1, 3.1.2): with Preview languages on, a language that isn't translated yet sets `lang` to it while the text stays English, and that English isn't marked as English. Fixed after 0.12.0: `lang` stays `en` until a language's catalog has translations, and `<T>` marks a message that falls back to English with `lang="en"`. `t()` returns a string, so English it falls back to isn't marked.
- Input purpose (1.3.5): the **User** field in Add Remote Engine turns autocomplete off. Fixed after 0.12.0: it's `username`.
- Labels (3.3.2): the Run dialog's port, variable and mount rows show only a placeholder, which goes away as you type. Fixed after 0.12.0 in the Run dialog's ports, variables and volumes, where a label over each column names its fields with the row's number. A build's arguments and cache sources, a sandbox's ports, and the Run dialog's secrets and devices still show only a placeholder.
- Error prevention (3.3.4): removing a saved log query happens at once, with no confirmation or undo. Fixed after 0.12.0: **Undo** takes its place for 10 seconds and puts it back where it was.
- Color and structure (1.4.1, 1.3.1): an app graph's network dots differ only in color, name their network only on hover and are hidden from screen readers. Fixed after 0.12.0: each dot carries its network's letter, the legend is a list that pairs each letter with its network, and each service's node names its networks.
- Dragging (2.5.7): a column's width, the Ask dock's width and a graph's position take a drag with a single pointer. Fixed after 0.12.0: a column's header menu and the dock's width menu have **Wider** and **Narrower**, and a graph's toolbar has pan buttons.
- Multiple ways (2.4.5): Sandboxes and Windows containers aren't in the command palette, though each has other ways in. Fixed after 0.12.0: each has a **Go to** entry, Windows containers while its Labs flag is on. Still open in 0.12.1: no record shows two ways to every detail page.

The audit itself leaves gaps the manual passes cover: its Tab walk stops after 30 stops and doesn't enter dialogs, menus, popovers or the Ask dock once they're open, it doesn't review axe's results that need a person, and when it drops target-size findings under the pinned page header or a toast, it reads only a route's first four.

## Results: 0.2.x surfaces, December 2026

Every route and tab of 0.1.2, 0.2.0, 0.2.1 and the unreleased work (88 routes and states) passes in all six modes. Found and fixed (issue #17):

- **Forced colors:** focus rings drawn with `box-shadow` vanished in contrast themes on the app graph and network map, the layer list and file trees, filter chips, build steps, the Packages list, Explore's cards and the pull dialog's results. A forced-colors rule now turns every focus ring into a `Highlight` outline, and selections drawn only by a tint (selected layer, tree row, table row, Settings section, engine card, palette and accent swatches, toggle buttons) get a thin one.
- **Label in Name (2.5.3):** the status bar version, engine cards, file history rows, insight marks and manifest JSON links had names that didn't contain their visible text.
- **Contrast:** the light syntax keyword color on a selected layer (4.2:1) and Shiki's light comment gray on surfaces (4.05:1); the insight subject link in dark was told apart only by color (now underlined).
- **Narrow window:** with the full sidebar at 960 px, Ask Quayside squeezed the page to 300 px and cut off table action buttons. The dock now lays over the page whenever a column beside it would leave less than 30rem, measured with the current text size and sidebar.
- **200% text:** the full sidebar's last items slid under the status bar (it now scrolls); Compare's file tree assumed 32 px rows and its rows overlapped (now measured); the Packages list's fixed row heights clipped (now scale with the text).
- **Tables:** the Images Tag column truncated its chips before other columns hid (now `keep`); long image, build, volume and network names truncated without the full text on hover.
- **Screen readers:** the log footer was a status region whose line count changed with every batch; the trace verdict was announced twice; layer totals ran "1.8 MB" and "251 added" together.
- **Focus Not Obscured (2.4.11):** a notification could cover the focused control; the main pane, and a detail page's summary that scrolls inside it, now keep a scroll padding clear of toasts while one shows.
- **Pointer:** the Files tab's permission labels used `cursor: help`.

## Left as they are

- **Trace steps and assistant steps aren't each announced while an answer streams;** the trace status reads the latest step and the assistant reads its answer when complete, which keeps Narrator from talking over itself.
- **Files tab rows for empty folders** keep the arrow cursor: they don't open.
- **The graph canvas and the log** carry floating toolbars and the Jump to Latest button over their content by design; the overlap check skips scrollers and canvases, and content scrolling beneath a control that floats over its scroller (the `app-logs-jump` route keeps Jump to Latest showing to cover it).
- **A toast covers what lies under it while it shows.** axe's target-size rule counts a button partly under one as too small: on `long-images` at the minimum window, the engine update notice covers part of the last rows' **More actions**. A toast leaves on its own or by its close button, and the main pane keeps a focused control clear of it (Focus Not Obscured, above), so the audit drops target-size findings under a toast, as it does under the pinned page header.
- **The command palette's list** scrolls but isn't a tab stop. Focus stays in the search field, which moves through the list by `aria-activedescendant`: the arrow keys, Home, End and the page keys reach every command and scroll it into view (the `palette-everyday` flow presses End). axe's scrollable-region-focusable rule allows that only when the field is a combobox, so the audit skips that rule for a list a field controls with `aria-autocomplete="list"`.
