# Accessibility

The release gate is WCAG 2.2 AA everywhere: keyboard, Narrator, Windows contrast themes, text at 200%, and every layout from the minimum window (960×640) to ultrawide. This page is the procedure for checking it and the latest results. The user-facing summary is `website/content/docs/accessibility.md`.

## Checking

Two scripts run axe (WCAG 2.0, 2.1 and 2.2, levels A and AA) plus Quayside's own rules. Against the demo, axe leaves out React Aria's hidden live region: when a button that announced a pending action goes away, the announcements left there still point at it for 7 seconds after a screen reader has read them, and axe would count each one as an image without a name.

```powershell
# Against the web demo: the real UI over mocked IPC (demo/fixtures). No app needed.
pnpm demo:build
pnpm a11y:demo                                      # serves dist-demo itself
pnpm a11y:demo --url http://127.0.0.1:4600/         # or check a running `vite preview --config demo/vite.config.ts`
pnpm a11y:demo --only compare,ai --modes light,forced --shots D:\shots
pnpm a11y:demo --workers 1                          # one route at a time; the default is one fewer than the CPUs, at most 3

# Against the running app, over WebView2's debugging port (see build-from-source.md)
pnpm a11y
```

`e2e/a11y-demo.mjs` drives headless Edge (or Chrome; `CHROME_PATH` overrides). It loads every route and tab fresh, in a browser context of its own that starts from what a returning user has stored, so no route sees another's state, including the steps that open things: row and **More** menus, Run, Pull and Compare With dialogs, the command palette (with **Start Watching**), the engine switcher, the shortcuts sheet, an image's file history popover (H on a tree row) and Dive/Dredge menu, a network trace and its Activity job, the AI page's request preview, a streamed answer and an approval card with a diff (the demo's `?scenario=approval`), the MCP confirmation, and Ask Quayside (Ctrl+J) before and after a question. Each route runs in seven modes:

| Mode | Window | Checks |
|---|---|---|
| `light` | 1280×800 | axe, pointer cursor, focus ring and Focus Not Obscured on a Tab walk, overlap, content cut off by the window, spill |
| `dark` | 1280×800 | axe (contrast) |
| `forced` | 1280×800, `forced-colors: active` | focus ring on a Tab walk with shadows dropped, controls drawn only by their background |
| `reduced` | 1280×800, `prefers-reduced-motion` | anything still animating |
| `text200` | 1920×1080, root font size 200% | overlap, content cut off by the window, spill, tables |
| `narrow` | 960×640, compact density | axe, overlap, content cut off by the window, spill, tables |
| `pseudo` | 960×640, compact density, the pseudo-locale (Preview languages on) | overlap, content cut off by the window, spill, tables, with every message from the catalog accented and about a third longer ([localization.md](localization.md#the-pseudo-locale)) |

Text at 200% sets the root font size, which is what Quayside's own **Text size** setting changes, so every `rem` (type, spacing, controls, column minimums) scales as it would.

The demo's `?scenario=long` gives the engines, a container, its Compose project, image, volume and network names, paths and versions far longer than usual. The `long-*` routes visit the pages that show them, because a layout that holds for `shop-web-1` can still break for a real registry path (#93).

The rules beyond axe:

- **Pointer:** every element with a click handler, and every button, link, tab, menu item, option, switch, checkbox, radio or tree item, has `cursor: pointer` (or an I-beam where a click starts typing), and no child resets it. Disabled controls and rows that do nothing (an empty folder) are skipped.
- **Focus:** Tab through each page from the main pane; each stop must show an outline or ring (in forced colors, an outline, since shadows are dropped) and be at least partly visible.
- **Overlap:** no two visible controls overlap, and no line of text overlaps another line or a control, measured as drawn and cut to whatever clips it. Allowed: a field's own adornments, content scrolling under a sticky header, and drawers, popovers and toasts laid over the page.
- **Cut off:** nothing runs past the window edge without a scrollable ancestor.
- **Spill:** no text or control runs out the side of a box that neither scrolls nor clips it. This is what a grid track or flex item sized to its longest word does. Quiet buttons that hang into the gutter by a negative margin are allowed that much.
- **Tables:** in every table cell, chips and badges (tags, ports, endpoints, lamps) show whole; links and names may truncate only with an ellipsis and their full text on hover. This is the `keep` column rule in `src/lib/columns.ts` at narrow widths and large text.

Results go to `e2e/_a11y/report.json` (ignored by git), with an ARIA snapshot and the live regions of the log viewer, layer tree, file history, trace, AI answer, approval card and Ask dock, for the screen reader review. The script exits 1 on any finding (`--report-only` always exits 0). CI's `a11y` job runs it on every change to the app's UI or the demo, one job per mode, and keeps the report and screenshots when a mode fails.

### Screen readers

Narrator can't be scripted here, so its review is the ARIA snapshots above plus reading the code. What to listen for when checking by hand:

- **Logs:** the log is `role="log"` with `aria-live="off"`, so streaming lines aren't read. Arrows move line by line; a line is named by its source, level and message (`aria-labelledby`), and an expandable line's disclosure button carries `aria-expanded`. F8 and Shift+F8 update a polite status with the error's position and message. Line counts aren't live.
- **Trace:** one hidden polite status reads each step as it finishes, then the verdict; the verdict banner itself is quiet (`Banner quiet`) so it isn't read twice.
- **Layer tree:** `role="tree"` with `aria-activedescendant`, levels, set sizes and expanded state; each item reads its name, change and size. H opens the history; its rows read "Layer 8: Added. … RUN …".
- **AI answers:** the answer streams into a polite region that's `aria-busy` until it's complete, then a status says "the answer is ready". Steps read their state in words ("done", "waiting for you").
- **Approval cards:** a labelled, described group that takes focus when it appears; Deny comes first and Approve is disabled for 800 ms. A status says the assistant is waiting.
- **Ask dock:** a labelled `complementary` region; focus moves to its field on open and back on close, and Esc closes it. Its resize edge is a focusable `separator` with its width as the value, and the arrow keys resize it. In full screen the sidebar and the page are `inert`.

## Results: 0.2.x surfaces, December 2026

Every route and tab of 0.1.2, 0.2.0, 0.2.1 and the unreleased work (88 routes and states) passes in all six modes. Found and fixed (issue #17):

- **Forced colors:** focus rings drawn with `box-shadow` vanished in contrast themes on the app graph and network map, the layer list and file trees, filter chips, build steps, the Packages list, Explore's cards and the pull dialog's results. A forced-colors rule now turns every focus ring into a `Highlight` outline, and selections drawn only by a tint (selected layer, tree row, table row, Settings section, engine card, palette and accent swatches, toggle buttons) get a thin one.
- **Label in Name (2.5.3):** the status bar version, engine cards, file history rows, insight marks and manifest JSON links had names that didn't contain their visible text.
- **Contrast:** the light syntax keyword color on a selected layer (4.2:1) and Shiki's light comment gray on surfaces (4.05:1); the insight subject link in dark was told apart only by color (now underlined).
- **Narrow window:** with the full sidebar at 960 px, Ask Quayside squeezed the page to 300 px and cut off table action buttons. The dock now lays over the page whenever a column beside it would leave less than 30rem, measured with the current text size and sidebar.
- **200% text:** the full sidebar's last items slid under the status bar (it now scrolls); Compare's file tree assumed 32 px rows and its rows overlapped (now measured); the Packages list's fixed row heights clipped (now scale with the text).
- **Tables:** the Images Tag column truncated its chips before other columns hid (now `keep`); long image, build, volume and network names truncated without the full text on hover.
- **Screen readers:** the log footer was a status region whose line count changed with every batch; the trace verdict was announced twice; layer totals ran "1.8 MB" and "251 added" together.
- **Focus Not Obscured (2.4.11):** a notification could cover the focused control; the main pane now keeps a scroll padding clear of toasts while one shows.
- **Pointer:** the Files tab's permission labels used `cursor: help`.

Left as they are:

- **Text size tops out at 120%.** 200% text works (it's what `text200` checks), but inside the app it's reached through Windows display scaling; the WebView's zoom keys are off. A 150% and 200% text size, or enabling zoom, is worth a follow-up.
- **Log lines aren't a grid.** A line's expanded state is on its disclosure button, not the line, because `aria-expanded` isn't allowed on the line's role. Making the log a `treegrid` would fix that and is a bigger change.
- **Trace steps and assistant steps aren't each announced while an answer streams;** the trace status reads the latest step and the assistant reads its answer when complete, which keeps Narrator from talking over itself.
- **Files tab rows for empty folders** keep the arrow cursor: they don't open.
- **The graph canvas and the log** carry floating toolbars and the Jump to Latest button over their content by design; the overlap check skips scrollers and canvases, and content scrolling beneath a control that floats over its scroller (the `app-logs-jump` route keeps Jump to Latest showing to cover it).
