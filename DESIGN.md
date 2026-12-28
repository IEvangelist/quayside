---
name: Quayside
description: Engine-honest cross-platform container desktop, marked like a shipping yard.
colors:
  galvanized-canvas: "light-dark(#fbfbfc, #15181b)"
  galvanized-chrome: "light-dark(#f0f2f4, #1b1f23)"
  plate: "light-dark(#ffffff, #22272c)"
  surface-hover: "light-dark(#e8ebee, #272d33)"
  surface-pressed: "light-dark(#dfe3e7, #2e353c)"
  rule: "light-dark(#dce0e5, #2c3238)"
  rule-strong: "light-dark(#c3c9d0, #3d454d)"
  ink: "light-dark(#15181c, #e9ecef)"
  ink-secondary: "light-dark(#49515a, #b4bcc4)"
  ink-tertiary: "light-dark(#5f6872, #939da7)"
  pink-ink: "light-dark(#ca0065, #ff4fa3)"
  pink-ink-hover: "light-dark(#9e1453, #ff6fb5)"
  pink-ink-ink: "light-dark(#ffffff, #1f0512)"
  pink-ink-soft: "light-dark(#fde4ef, #3a1428)"
  signal-ok: "light-dark(#18794a, #4fc483)"
  signal-warn: "light-dark(#925600, #e6a940)"
  signal-danger: "light-dark(#be2930, #f2706f)"
  signal-info: "light-dark(#1d62b5, #6eaaf2)"
typography:
  welcome-title:
    fontFamily: "Segoe UI Variable Display, Segoe UI, system-ui, sans-serif"
    fontSize: "1.75rem"
    fontWeight: 600
    lineHeight: 1.15
    letterSpacing: "-0.015em"
  page-title:
    fontFamily: "Segoe UI Variable Display, Segoe UI, system-ui, sans-serif"
    fontSize: "1.375rem"
    fontWeight: 600
    lineHeight: 1.2
    letterSpacing: "-0.01em"
  section-title:
    fontFamily: "Segoe UI Variable Display, Segoe UI, system-ui, sans-serif"
    fontSize: "1rem"
    fontWeight: 600
    lineHeight: 1.3
  body:
    fontFamily: "Segoe UI Variable Text, Segoe UI, system-ui, sans-serif"
    fontSize: "0.875rem"
    fontWeight: 400
    lineHeight: 1.45
  label:
    fontFamily: "Segoe UI Variable Text, Segoe UI, system-ui, sans-serif"
    fontSize: "0.8125rem"
    fontWeight: 600
    lineHeight: 1.3
  stencil:
    fontFamily: "Segoe UI Variable Text, Segoe UI, system-ui, sans-serif"
    fontSize: "0.75rem"
    fontWeight: 700
    letterSpacing: "0.08em"
  code:
    fontFamily: "Cascadia Mono, Cascadia Code, Consolas, monospace"
    fontSize: "0.8125rem"
    fontWeight: 350
    letterSpacing: "0.02em"
rounded:
  r0: "2px"
  r1: "3px"
  r2: "5px"
  r3: "8px"
  pill: "999px"
spacing:
  s1: "4px"
  s2: "8px"
  s3: "12px"
  s4: "16px"
  s5: "20px"
  s6: "24px"
  s8: "32px"
components:
  button-default:
    backgroundColor: "{colors.plate}"
    textColor: "{colors.ink}"
    rounded: "{rounded.r2}"
    padding: "0 12px"
    height: "32px"
  button-default-hover:
    backgroundColor: "{colors.surface-hover}"
  button-primary:
    backgroundColor: "{colors.pink-ink}"
    textColor: "{colors.pink-ink-ink}"
    rounded: "{rounded.r2}"
    padding: "0 12px"
    height: "32px"
  button-primary-hover:
    backgroundColor: "{colors.pink-ink-hover}"
  button-quiet:
    textColor: "{colors.ink-secondary}"
    rounded: "{rounded.r2}"
    padding: "0 12px"
    height: "32px"
  input:
    backgroundColor: "{colors.plate}"
    textColor: "{colors.ink}"
    rounded: "{rounded.r2}"
    padding: "0 12px"
    height: "32px"
  nav-link-current:
    backgroundColor: "{colors.pink-ink-soft}"
    textColor: "{colors.ink}"
    rounded: "{rounded.r2}"
    height: "34px"
  port-chip:
    backgroundColor: "{colors.galvanized-chrome}"
    textColor: "{colors.ink}"
    typography: "{typography.code}"
    rounded: "{rounded.r1}"
    height: "22px"
    padding: "0 8px"
  table-row:
    height: "40px"
---

# Design System: Quayside

## Overview

Quayside is a working tool for developers who switch in from an editor, check what's running, act and leave. The world is a shipping yard, read quietly. Containers are marked so their state is legible at a glance. IDs are stenciled in grouped blocks, detail pages read like a manifest of fact tiles, and the only illustration is a hairline elevation of an intermodal container. Everything else stays out of the way: one system UI family, galvanized cool neutrals, and a single container-stock accent.

The surface is Operate mode. Familiar affordances (sidebar, sortable tables, status bar, command palette) beat novelty. Brand lives in precise details: stencil labels, lamp shapes, grouped codes, the layer-block pull progress.

Key characteristics:
- State before chrome: state, health, ports and live usage are visible without a click.
- Honest capability: actions an engine can't perform are disabled and say why.
- Background by default: long work streams progress into the status bar and Activity panel.

## Colors

Restrained: galvanized neutrals carry the whole surface; the accent (Pink Ink by default, the brand's own pink) is reserved for primary actions, the current selection, focus and progress. Every color token is a `light-dark()` pair, and forced-colors mode hands each role to a system color.

### Palettes
The neutrals (surfaces, lines and three inks) come from a palette: Galvanized (default), Harbor, Graphite, Linen, Sage, Dusk, Ink, Mondrian, Midnight or High Contrast, each with a light and a dark side. The accent is chosen separately from eleven (Pink Ink, the default; Container Orange, Ocean Blue, Maroon, Evergreen, Harbor Teal, Violet, Rose, Mondrian, Amber, Graphite); every one passes 4.5:1 as text on every palette's surfaces in both themes, and its ink passes on it.

### Theme pairings
Two palette and accent pairs recreate themes people already love. **Ink + Pink Ink** follows PinkInk for VS Code: blackened-plum surfaces with darker chrome (or crisp white with cool-gray chrome), neon pink for actions and selection, and its cyan for links, the caret and the terminal cursor. **Mondrian + Mondrian** follows the GitHub Copilot app's Mondrian: deep indigo layers (`#1a1a2e`, `#1e1f35`, `#28283b`), its purple for actions (lifted slightly in dark to pass contrast) and its blue for links. The light side of Mondrian is our own: white canvas, indigo ink. Accents with a partner color set `--accent-2`; for every other accent it equals `--accent`. Their swatches show both colors (Pink Ink split diagonally, Mondrian in four primary blocks).

### Density
Comfortable is the default. Compact tightens everything, not just rows: table rows and headers, nav links, the status bar, controls, page gutters, section and Settings spacing, fact tiles, and fits more palette cards per row. It also hides secondary row details.

### Accent Reach
The accent always marks text selection, the caret, native controls, the sorted column's arrow, the current page's count and hovered row links, on top of buttons, switches, tabs, sliders, progress and focus. How much further it goes is a setting:
- **Subtle:** controls only.
- **Tinted** (default): a 6% wash of the accent through the title bar, sidebar and status bar; fact icon wells and selected segments pick it up.
- **Vivid:** Tinted, plus an accent-filled status bar and current nav item, with accent ink on both. Palettes are scoped token blocks that also apply to `[data-palette-preview]`, so Settings renders each as a live mini window in whichever theme is showing; switching between light and dark redraws them all. Every palette passes WCAG AA text contrast in both themes.

### Type and size
Interface, code and reading fonts are separate choices (`--font-ui`, `--font-mono`, `--font-prose`); pickers list only installed fonts, each shown in its own face. Text size (Small 90%, Default, Large 110%, Larger 120%) scales the root, so everything in rem keeps its proportions. All appearance choices apply live and before first paint (`public/boot.js` mirrors `applyAppearance`).

### Primary
- **Pink Ink** (`pinkink`, the default): primary buttons, current nav item tint, focus rings, active tab rule, chart lines, filled pull-layer blocks, with its cyan partner (`--accent-2`) for links, the caret and the terminal cursor. It matches the mark's container. Users can swap it for any of the other ten; every option passes 4.5:1 on every surface in both themes.

### Neutral
- **Galvanized Canvas** (`galvanized-canvas`): the main content field.
- **Galvanized Chrome** (`galvanized-chrome`): the cooler second layer for the sidebar, status bar, table headers and toolbars.
- **Plate** (`plate`): raised surfaces such as tables, fact tiles, popovers and dialogs.
- **Ink, Ink Secondary, Ink Tertiary**: three text steps, all at 4.5:1 or better on every surface.

### Named Rules
**The Lamp Rule.** Status is a lamp shape plus a word, never color alone: filled circle (running), check circle (healthy), hollow circle (exited), dashed circle (created), pause bars, spinning arc (starting, restarting), triangle (unhealthy), crossed circle (dead). Signal colors tint the shape; the word carries the meaning.

**The One Accent Rule.** Accent never decorates. If it isn't a primary action, the current place, focus or progress, it's neutral.

### Tokens Are the Only Source
Every value in `app.css` comes from `tokens.css`: colors, type (size, weight, leading, tracking, family), radii, shadows and rings, line widths (borders, outlines, strokes), opacity, z-layers, timings and loops, and spacing. Nothing is written raw.
- **Scales:** text `--text-4xs`…`--text-title-lg`; weights `--weight-regular`…`--weight-bold`; leading `--leading-none`…`--leading-loose`; tracking `--tracking-display`…`--tracking-stencil`; spacing `--s0` (2px) through `--s16`, with `--hairline`, `--stroke`, `--ring`, `--stripe` and `--ring-wide` for lines; radii `--r0`…`--r3`, `--r-pill`, `--r-round`, `--r-tile`; opacity `--opacity-trace` (0.07)…`--opacity-strong` (0.75), with 0 and 1 written plainly; layers `--z-under`…`--z-skip`; one-shot timings `--dur-*` (zeroed under reduced motion) and loops `--loop-*`.
- **Roles, not values:** single-purpose colors get a role name (`--danger-ink`, `--syntax-keyword`, `--caption-close`, `--brand-container`), and composite shadows get one too (`--shadow-raised`, `--shadow-float`, `--focus-ring`). Mixing token colors with `color-mix()` is a derivation and is fine.
- **Palettes live in tokens.css:** the eight service colors (`[data-color]`), severities (`[data-sev]`) and accent swatches (`[data-swatch]`).
- **Components too:** inline styles and SVG fills in TS/TSX use `var(--…)`. Code that needs numbers, like xterm's font size, reads them from the tokens at runtime. The brand mark draws from `--brand-*`.
- **What stays literal:** component geometry (a popover's width, an icon's box, a drawing's coordinates), percentages, and `em`, `ch`, `vw` and `vh`, which track text or the window. A rare exception carries a `token-exempt: <reason>` comment on its line. Treat each one as a smell to remove, not a pattern to copy.
- **Enforced:** `src/test/tokens.test.ts` runs with `pnpm test` and fails on any raw color, type value, radius, shadow, line width, opacity, layer, timing or off-scale spacing in `app.css`, and on raw colors or lengths in component styles.
## Typography

**UI:** Segoe UI Variable (Text for body, Display for titles), falling back to Segoe UI and system-ui.
**Codes:** Cascadia Mono at weight 350, used only for identifiers, image references, ports, commands, logs and JSON.

### Hierarchy
- **Welcome title** (600, 1.75rem): the first-run engine chooser only, the one screen with no table to anchor it.
- **Page title** (600, 1.375rem): one per view, beside live counts in secondary ink.
- **Section title** (600, 1rem): settings sections, dialog titles, empty-state titles.
- **Body** (400, 0.875rem, 1.45): everything else; tables use the same size.
- **Label** (600, 0.8125rem): field labels.
- **Stencil** (700, 0.75rem, 0.08em tracking, uppercase): Compose project names, fact-tile labels and summary section names only.
- **Code** (350, 0.8125rem, 0.02em): IDs are shown as 12 characters in groups of four.

### Named Rules
**The Stencil Rule.** Uppercase tracked labels are reserved for things painted on a container: project bays, fact labels and summary sections. Never for headings, buttons or eyebrows.

## Layout
Every page fills the content area at any width, with the sidebar expanded or collapsed; there are no fixed max widths on data pages (prose keeps a 72ch measure). Fact tiles balance their rows (3 + 2, not 4 + 1) and grow to fill each row.

The window is never smaller than 960 by 640. A fixed sidebar (15rem) over a scrolling main column, with a status bar spanning the bottom. Pages use 20–24px gutters and a 16px vertical rhythm. Below 860px window width the sidebar collapses to a 56px icon rail with hover and focus labels. Tables fit their columns to the content they hold, then drop low-priority columns (Created, then CPU, Ports, Memory, Image on Containers) when even their minimum widths don't fit, rather than overflowing. A row of tabs that outgrows its bar, as at 200% text, scrolls sideways rather than running into the buttons beside it. Settings keeps its section index beside the content at every supported size; the index narrows with the page and scrolls on its own when the window is short.

## Elevation & Depth

Quietly lit. Raised surfaces catch light from above: a 1px top highlight, a tight contact shadow and a soft, wide falloff. The chrome (title bar, sidebar, status bar) carries a fine grain, an ink-colored speckle mask that reads the same in light and dark, so it feels like material rather than flat fill. Forced colors removes shadows and grain.

### Shadow Vocabulary
- **Plate** (top highlight, `0 1px 2px`, `0 8px 20px -12px`): tables, fact tiles, cards, charts, graphs, settings groups, palette cards, engine plate.
- **Control** (top highlight, `0 1px 2px`): default buttons.
- **Pop** (top highlight, `0 2px 6px`, `0 24px 48px -16px`): popovers, menus, dialogs.

### Accent Light
What's primary or selected is lit, not just filled: primary buttons carry a soft top-to-bottom gradient, a top highlight and a faint accent bloom; the current nav link fades from an accent tint into the sidebar with a 2px accent bar on its leading edge; the selected segment sits slightly raised.

### Motion
- **Pages** change inside a view transition. The chrome holds still; the page fades through (out in 90ms, in over 240ms) and moves by direction: deeper pages arrive from the right, going back arrives from the left, switching sections rises slightly. The name of a pressed row flies into the detail page's title. Filter, sort and tab changes don't animate.
- **Lamps** for running things glow softly and light up as they arrive.
- Under reduced motion all of it drops away.

## Shapes

Boxy, like the subject: 2px for micro marks (layer blocks, progress tracks, search highlights, the tab rule), 3px for chips and codes, 5px for controls, 8px for plates and overlays. Only switch tracks are pill-shaped.

## Components

### Buttons
Default (plate with strong rule), Primary (the accent), Danger (signal red, confirmations only) and Quiet (transparent, for secondary toolbar actions). Height is 32px, or 26px for the small size. Icon-only buttons always carry an accessible name and a matching tooltip. Start and Stop glyphs are filled so they never read as checkboxes.

### Page Titles
Every page the sidebar opens (Containers through Security, plus Explore, Deploy, AI, Diagnostics and Settings) starts with its sidebar glyph in a 32px accent-soft tile beside the h1, via `PageHeading`, so the title matches the item that opened it. Detail pages keep plain titles: the object's name anchors them.

### Header Actions
Page and detail headers share one right-aligned cluster (`.header-actions`), with buttons 8px apart and all the same size. Left to right:
1. Destructive actions (Remove, Delete) as quiet icon buttons with a tooltip.
2. Secondary actions; related ones join into a `ButtonGroup` (Stop | Restart, Import | Build…, Export… | Import… | Clone…, Pull Again | More, Edit… | More).
3. The primary action, always rightmost, matching dialogs.
A stopped container's primary is Start; a running one with a web port is Open in Browser.

### Chips
**Port chips** link to `http://localhost:<port>`. Unpublished ports use a dashed border and tertiary ink.
**GPU chips** follow a container's ID: a 3px outlined chip with the GPU glyph and "GPU" in sentence case (the Stencil Rule keeps it out of uppercase), its tooltip naming the GPUs and what they give the container, such as "Every GPU, with CUDA and DirectX 12." What a GPU gives is a row of the same outlined chips (**CUDA**, **DirectX 12**, `/dev/dri`, **Vulkan**) beside the Run dialog's GPUs choice and each engine's lamp in Settings > Engines > GPUs. Those rows put the name, lamp, chips and sentence beside their buttons, then let the setup checklist and Check GPU's step timeline (the trace's steps) span the row.
**REMOTE chips** mark an engine on another computer, the way DEBUG marks a debug shell: a 3px stencil chip in info ink on info-soft, after the engine's name on the plate and on its switcher card, and in the status bar before its `user@host` and the round-trip lamp. The lamp follows the Lamp Rule: a filled circle with the milliseconds under 150 ms, a triangle reading **Slow, 180 ms** from 150, a crossed circle reading **No answer**, and a spinning arc reading **Measuring** before the first reading.

### Inputs / Fields
32px fields on plate with a strong rule; focus adds a 1px accent outline. Search fields carry a leading icon and a clear button. Errors sit inline below the field in signal red. **Search stays in reach:** a search or filter box above scrolling content pins to the top of the pane (`.page > .toolbar[role="search"]`, or a `.page-header` holding a search, as in Settings). The bar goes full-bleed on the page background, and a hairline and soft shadow fade in over the first few pixels of scroll (a scroll-driven animation). Anything else that sticks beneath it, like Settings' section list and jump targets, offsets by `--sticky-head`.

### Navigation
The sidebar holds the engine plate, nav links with counts, and Settings pinned at the bottom. **Information architecture:** the top group is what lives on the engine (Containers, Apps, Images, Builds, Volumes, Networks, Storage, Security); the lower group is tools that work across it (Explore, Deploy, AI, Diagnostics), then Settings. A new page joins the group that matches: a kind of object goes on top, a way of understanding or acting on everything goes below. AI sits beside Diagnostics, its closest neighbor: both explain what the other pages show. The current nav link takes the accent light (see Accent Light), with an accent-colored icon.

### Detail Header and Fact Tiles
Detail pages open with a hero: the name, one status line (lamp, then dot-separated facts such as uptime, size and age) and actions on the right. Below it, a dense, responsive `dl` grid of fact tiles: a neutral 32px icon well, a stencil label, and a body or code value, with an optional copy action. Long values truncate with the full text on hover, and wide facts (endpoints, long commands) span two columns. Published ports render as single-line endpoint pills (`localhost:18089 → 80/tcp`) that open in the browser while the container runs; exposed-but-unpublished ports are dashed. In focus mode the hero and tiles fold away so the active tab fills the page below the breadcrumb.

### Sections
Every content section uses the shared `Section` component (`src/components/Section.tsx`). Its header row tints on hover, and clicking anywhere on the row (except its own buttons) folds the section. A right-aligned chevron is always visible and is the accessible control (`aria-expanded`); it turns to point right when folded. Height animates unless motion is reduced. Folded state is remembered per kind of page, so folding Mounts on one container folds it on all of them. Header actions hide while folded. **Folded sections stack close:** two folded sections in a row sit 4px apart, like a list of headings, while an open section keeps the full gap on both sides. Stacks declare their gap as `--stack-gap`, so one rule fits Settings, Diagnostics and detail summaries.

### Settings
Rows read text on the left, control on the right (the accent row too, with the current accent named in a tag after its label); under 34rem of row width the control drops below. Few-option choices (theme, text size, density, motion, retention presets) are joined segmented controls, the same as toolbar filters; accent is a row of round swatches with the current name beside them. Font rows preview the chosen face in a framed sample under their hint; while the list is open, the sample follows the option you hover or arrow to (marked Preview, accent-framed) and returns when the list closes. Each option shows a few telling glyphs in its own face. Search highlights matches in labels and hints. A section's Reset only appears once something in it differs from the default. Keyboard shortcuts flow into columns.
**Locked settings:** a setting an organization's policy locks keeps its row: a lock and "Set by your organization" in tertiary ink after the label (the tooltip names the registry key or file, and screen readers hear it), and its control disabled, wherever it appears (the title bar's theme button, the log toolbar's switches, Security's Scan with, Settings > Network's proxy fields). A certificate the policy adds sits in Settings > Network's list with "Added by your organization" where Remove would be. Reset skips it and it never counts as changed; a policy's starting values become what Reset goes back to. About then starts with Managed by your organization and View Policy, a wide dialog of where the policy comes from, its keys by section with each value (and the place that set each one, when more than one place sets keys; secrets show a Masked tag), anything skipped with a warn triangle, and Read Again. The keys scroll; the title and buttons stay in view at the minimum window.
**Something on the system:** a row about something Quayside put outside itself, such as Settings > Command line's `quayside` on the PATH, shows its state under the hint as a lamp (On your PATH, Not on your PATH, Another quayside comes first) with the exact path in mono beside it, and offers one action at a time: Add to PATH, or a quiet Remove. When two rows on the page share those words (the docker CLI's row does), the accessible names add what they act on ("Add to PATH for quayside"). An action that asks for an administrator's password confirms first, saying what it adds and that the system will ask. Where Quayside can't do it, the row gives the command to type instead, with a copy button.

### Labs
Settings > Labs lists features that change the system, need administrator rights, open a listener or run in the background; each is off until turned on. A row is the name with a PREVIEW stencil chip, one sentence, then What changes (a disclosure listing each effect as an icon and a few words: listens, downloads, installs, asks for administrator rights, runs in the background, changes, writes, sends) and Docs, with the switch on the right. The first Turn On opens a card under the row in the approval card's warn-soft plate: the effects again, "You can turn it off here at any time", then Cancel (focused) and Turn On; Esc cancels and focus returns to the switch. A locked row shows who holds it (the organization or QUAYSIDE_FEATURES); one that can't run here says why ("Windows only") beside a ban icon in tertiary ink; one waiting for a restart says so in info ink. A flag that keeps what it recorded (the change timeline) opens a second card when it goes off, in the same plate: how much it keeps and for how many, then Keep It (focused) and Delete Recorded Changes; the palette's Turn Off toast links to it with Review What It Kept. With nothing in it, Labs says so plainly: a flask in a neutral well, what Labs is for and Learn about Labs. The command palette's Labs section offers Turn On and Turn Off, and a first Turn On goes to the card instead.

### Brand
The mark is a Q whose tail is a shipping container, set down where the tail would be: a quay is where containers are landed. The container is the hero, about a third of the tile's width, with four ribs so it reads as corrugated steel even at 32px. Colors come from the Pink Ink theme: a white ring heavy enough to read as a Q at 16px, a hot-pink container (`#FF4FA3`, ribs `#B3005F`), on a near-black ink tile (`#2A2433` to `#141118`) with a faint top-lit hairline. The ring is masked (not outlined) around the container, so the cut stays clean over the gradient at any size. The colors are fixed, not themed. Sources: `BrandMark` in `components/art.tsx` (title bar, splash, About), `public/logo.svg` (favicon), and `src-tauri/icons/` generated with `tauri icon` from a 1024px render of the same SVG.

### Updates
Quayside updates itself from signed GitHub releases, on a **Stable** or **Preview** channel (Settings > Updates).
- **Install updates:** Automatic (the default) checks 10 seconds after launch and every 6 hours, downloads in the background, then asks once with a "ready" toast and a "Restart to update" item in the status bar. Notify Me only says an update is out. Manual checks only when you ask (Check Now, or Check for Updates in the command palette).
- **The update dialog** is the one place an update happens. It shows the current and new versions as pills, the release date, release notes rendered from the CHANGELOG section, download progress, then Restart and Update. A restart waits for running jobs (pulls, builds, scans) and says so; Restart Now overrides that. Later closes the dialog; a failed download or install leaves the current version in place and says why.
- **After an update:** a toast names the new version with What's New, and About shows "Up to date" (or the available version as a button) beside the version pill, plus an Update history list.
- Only builds signed with Quayside's key install. See docs/releasing.md.

### History
Back and Forward sit in the title bar at the sidebar column's right edge, ending exactly where the sidebar's content does; in the rail they sit just past the mark. Each is enabled only when there's somewhere to go: Forward empties when you open a new page, as in a browser. Alt+←/→ and the mouse's side buttons do the same.

### Splash and About
Startup shows a splash over the window body (the title bar stays live): the mark, name and version, an accent sweep, and a line saying what it's waiting on (finding engines, then connecting to the engine by name). It fades out as soon as the first page's data is in, or after six seconds at most; under reduced motion the sweep holds still. It replaces the old workspace-shaped skeleton. **About** is the first Settings section (also the palette's About Quayside, and `/settings?section=about`): a hero with the mark, name, its pronunciation (`/ˈkiː.saɪd/ key-side`, since people often guess "kway"), version pill, one-line description, Release Notes and GitHub; then System details (Quayside, engine, platform, WebView2, Tauri) with Copy, beside Get help (Report a bug, prefilled with those details; Diagnostics).

### Status Bar
The running version leads the bar (`v0.1.0`, a quiet link to About), then a divider, then the engine lamp and state. A shade deeper than the sidebar at every accent reach, so the two read as separate. Engine lamp and version on the left. On the right, quiet tools, then a hairline divider, then Activity. The tools are a sparkle that opens the AI page, shown only while AI or the MCP server is on (it's state, like the engine lamp, and its tooltip says where both stand), the **recent log** (Quayside's own engine commands, registry requests and app calls, newest first, with an Everything/Failed filter and links to the log folder and Diagnostics) and **keyboard shortcuts**. The log panel keeps a fixed height, so switching to an empty filter shows a centered empty state instead of collapsing. A red count on the log marks failures since you last looked; an app call and the engine command it failed on count once.

While Resource saver rests the engine, the engine lamp is a moon with Resting: a spinning arc with Going to rest or Waking on the way, and an alert with Didn't wake when waking failed. A slim info bar over the page, the connection bar's shape, says when the engine stopped and what that freed, with Wake Now; it turns amber with Try Again when waking fails. Lists under it keep what they showed.

### Tables
Every data table sizes its columns from what's in them (`useColumnLayout` in `lib/columns.ts`), so the space goes where the values are.
- **Fit:** each column is measured at its natural width in the real DOM (fonts, lamps, chips and two-line cells included), then clamped to its `min` and `max`. Checkbox and row-action columns are `fixed` to their content.
- **Fill:** spare room first lets clipped values show in full, then grows the column that carries the row (Name, Image, Summary) up to its cap. Past every cap, wide windows share what's left evenly across the data columns, so no single column swallows a maximised window. One pixel of slack keeps rounding from summoning a scrollbar.
- **Shrink, then hide:** when space is short, flexible columns give way in proportion to their excess, and columns hide by `hide` rank only once their minimums can't fit. Hidden columns come back at the width they left.
- **Resize:** drag a column's trailing edge (a hairline shows while the header is hovered; the accent line while dragging), or with the keyboard press Enter on a header's resizer, use the arrow keys, then Enter or Escape to finish. Space sorts. Double-click an edge to fit it again. Dragged widths persist per table; dragging wider than the frame scrolls sideways rather than squeezing others below their minimums.
- Live values (CPU, memory, ages) only ever widen a column while the same rows are showing, so the layout never twitches. Compose groups on Containers share one layout so their columns line up.
- Key-value tables (container summary) size the key column to the longest key and wrap values; the Diagnostics call log keeps fixed columns because its rows expand into full-width details.

### Graphs
Graphs appear only where they explain something a table can't, each beside the table that says the same thing in text. No graph library: absolutely positioned HTML nodes (real links, so Tab and Enter work) over an SVG edge layer, on a faint dot grid.
- **App graph** (an app's default tab; Services is the table): columns by dependency depth; edges point from a service to what waits on it, dashed in the accent and labeled when gated ("when healthy"). Nodes show status, image, published ports, volumes, bind-mounted folders and colored network dots, with a legend. Init steps have a dashed border, an Init tag and their outcome written out (Completed, Failed (exit 3), Running), and sit left of what waits on them. Sidecars hang under their main, indented on a dotted bracket, as compact nodes with a Sidecar tag.
- **Network map** (Networks, default view; List is the table): networks on the left, containers on the right ordered to minimize crossings. Containers on more than one network are marked "Bridges N".
- Hovering or focusing a node dims everything it isn't connected to; Highlight Connections in its menu pins that until Esc or a click on empty canvas.
- **Frame** (GraphFrame): fills the space the page leaves and fits the graph to it, never past 150%. Ctrl+wheel or pinch zooms at the pointer; the wheel or a drag on empty canvas pans; + − 0 1 zoom, fit and reset; arrows pan when the canvas has focus; double-click empty canvas to fit. Legend floats top left, toolbar (zoom, fit, export) top right.
- **Export** (toolbar or canvas menu): Copy Image, Copy as Mermaid, Save as PNG/SVG/Mermaid. The SVG is drawn from the layout in the current theme's colours as plain hex; PNG is that SVG at 2×. Files go through xport_save, which only writes .png, .svg, .mmd and .md.
- **Context menus**: service and container nodes get Open, Logs, Terminal, Trace a Request (opens the container's Network tab), Open in Browser, Start/Stop, Restart, Highlight and Copy; network nodes get Open, Highlight, Copy and Remove (custom, unused only); empty canvas gets zoom and export.
- Considered and left as tables: image lineage, volume usage (Used By is clearer as a list) and resource history (Stats already charts it).

### Network Diagnostics
"Why can't A reach B?" has three homes: a container's **Network** tab, an app's **Network** tab, and **Trace a Request…** on the Networks page (also in the command palette).
- **Trace a Request:** pick From (fixed on a container's page) and To: a container or service name from a combobox (running and same-network first, with their ports), `host:port`, or a URL. Port is inferred when the target has exactly one; otherwise its ports appear as one-click choices. The steps (start a probe, look up, shared network, listening, connect, HTTP) reuse the build step timeline: each appears, resolves with a lamp, a one-line result and the time measured inside the container, and expands to a plain explanation plus evidence (the reproducible command, copyable, and its output). Failed steps open on their own. A verdict banner follows (Reachable in green, a warning in amber, Not reachable in red) with one sentence, a concrete fix and a copyable snippet; Copy Report puts the whole trace on the clipboard as Markdown. Cancel stops the probe and removes its helper.
- **Before the first trace** a note says why Quayside pulls a small helper image, and the button reads Pull Helper and Trace. Engines whose behavior isn't verified yet say so under the form; a step an engine or situation can't do shows as Skipped with the reason.
- **Findings** list known mistakes found from inspect data and nginx configs, most serious first: lamp and word (Problem, Warning, Note), a title, what it means, "Fix:" and an optional snippet with Copy. An empty list says what was checked.
- **Network Doctor** (Diagnostics' Network Doctor tab, and Trace a Request's Through the Host mode, a segmented choice beside Between Containers): From and To, then a path strip on a surface-2 plate with a station per hop (the container, where the engine runs, this computer, the proxy, the host). A station is a 40 px ring with the hop's icon in its status color, the hop's label and a lamp with the word; a skipped hop has a dashed ring. The first hop where the way out breaks says Breaks here in danger ink, and the line past it and the stations beyond are dashed, so the break never rests on color. Stations are buttons that move focus to their group of steps; in a narrow panel they stack as rows. Below: the verdict banner (The way out works, with a warning, or is broken) with Run Again and Copy Report, then fix plates (surface-2, hairline, an icon per kind, a title, one sentence, a snippet, and the action: Trust…, Apply…, Turn On…, Create a Network…, Open Ports), then the steps under a heading per hop, reusing the trace's step rows, with warnings and failures open. A fix that changes something opens a "What will change" dialog first (the engine Apply list's look: icon, verb, what it touches, one plain line), with Cancel focused.

### Ports
One table of every published port, built from the container list the window already has plus Quayside's port-forwards, so the page adds no engine calls.
- The address is the row header, in mono, and a button that opens it in the browser, with where it listens under it (Every network interface, This computer only, This address only). Status is a lamp and a word: HTTP and its code (green, amber from 400, red from 500), HTTPS with a lock, TCP open, No reply in amber, Closed in red, Not checked idle, with the page's title, redirect or content type on the line under it. Goes to carries an icon for the kind (container, app service, sandbox, Kubernetes) and links to it.
- Held by names the program in mono, with "Engine relay · PID n" or "Port-forward · PID n" under it. Another program on the same port turns that line amber, with a warning icon and "node.exe listens too".
- The toolbar adds All, Web and Problems (with its count) beside the filter, and "Checked at" on the right; Check Again (quiet) and Check a Port… (primary) sit in the header. Checks run once a minute, only while the page shows.
- Reserved by Windows is a Section, folded until Windows' dynamic range starts below 49152 or the read fails. The ranges are a key-value table. Freeing a range is an ordered list of steps, each a title, one sentence and a Snippet to copy, closed by "Quayside never runs these" with an info icon: commands that need an administrator are shown, never run.
- Check a Port is a dialog with one field and Check, then a quiet verdict banner inside a polite live region (free in green, published as info, in use in amber, reserved in red), the next free port with Copy, and the freeing steps when Windows reserved it.
- Open in Browser on a container with several web ports is a menu of addresses with what answers at each; the pick is remembered by container name. After that the primary button opens it at once, and a chevron icon button beside it reopens the menu with a check on the current port and Ask Each Time.
- In the Run dialog a port another program holds is a field warning (amber icon and text, a status, never blocking); a port Windows reserved is a field error that blocks Run.

### Create a Network
A wide dialog (`?create=1` on the Networks page, or Create a Network… in the palette) where only the name is needed and every other choice explains itself.
- **Driver** is a segmented choice (Bridge, Macvlan, IPvlan, Overlay) with one sentence on the chosen one under it. Drivers the engine can't make stay in the row, disabled, and their reasons follow as lines with a ban icon, grouped when they share one ("Macvlan, IPvlan and Overlay: WSL Containers makes bridge networks only.").
- **Fields check as you type** with the shared field tones: an error (red, `aria-invalid`) replaces the field's description and blocks Create, which moves focus to the first wrong field; a warning (amber icon and text) and a note (info icon) never block. When the fix is certain, a quiet button under the field applies it ("Use 10.231.9.0/24", "Use IPvlan"). Messages match the backend's refusals word for word.
- **Suggest a Free Subnet** sits beside Subnet with a radar icon. Its answer is a status line with a green check that says what it checked and how long it took ("Nothing here uses 172.22.0.0/24: checked 3 networks and 5 routes, including GlobalProtect's, in under a millisecond."). The dialog reads what's in use as it opens, so the press answers at once.
- **In use here** is a disclosure (chevron, `aria-expanded`) whose label counts what was read. It opens to an address strip and a table. The strip cuts one private range into sixteen mono-labelled cells: network (solid neutral), route (hatched), VPN (amber), free (empty), with the subnet being made outlined in the accent; it's `aria-hidden`, because the table (Subnets in use) says the same in words, with a VPN tag on VPN routes. In forced colors, network cells fill with CanvasText, VPN cells take a dashed border and the new subnet a Highlight outline.
- **LAN drivers** add Parent interface, filled in from the default route's interface, its network in the description, and a quiet "Use wlp2s0's Network" that fills subnet, gateway and the top of the range.
- An engine refusal shows as a danger banner at the top of the dialog ("The network wasn't created"), and the form keeps what was typed. Created networks toast with Open Network.

### Remote Engines
Docker Engine or Podman on another computer, reached over SSH, is an engine like the others: the switcher lists remote engines under this computer's, behind a "Remote engines" title, with the same cards plus a REMOTE chip and `user@host` in monospace as the card's line. A remote card's lamp reads Not checked until the switcher has read it (once a minute at most, when it opens).
- **Add Remote Engine** is a wide dialog in Create a Network's shape, opened from the switcher's foot (a quiet Add Remote Engine… beside Check Again), Settings > Remote engines, the Welcome page and the palette: Engine (segmented Docker Engine / Podman, with one sentence on how Quayside drives it), Host (a combobox of `~/.ssh/config` aliases that opens as you type or from its chevron, with what the alias resolves to under it; pasting `ssh://user@host:port` splits into the fields), User and Port side by side with the config's values as placeholders, Sign in with (segmented SSH agent / Key file, the key a select of `~/.ssh`'s private keys with Choose File… beside it), and Name, filled from the host until typed.
- **Connection test** sits below a hairline at the foot of the form and reuses Trace a Request's step timeline and verdict banner, streamed: SSH client, SSH connects, Engine found, Version, API reachable, Round-trip time. When the verdict lands it scrolls to the top of the dialog's view. A failed or warning verdict carries Copy Report and the fix, with a snippet to copy when there's a command.
- **A new host key** replaces the banner with a warn-soft panel: a fingerprint glyph and the host's name, the key type and its SHA-256 fingerprint in monospace blocks of eight (the full string for screen readers), the `ssh-keygen -lf` command to compare with on the host, and one action, Trust and Test Again. Nothing else trusts a key.
- **Buttons** read Cancel, Test Connection (primary until a test passes, then Test Again), Add, and Add and Use (primary once the test passed for exactly what's in the form). Changing the host, user, port, engine or key after a test disables both adds and says "You changed the connection since this test. Test it again." While a test runs, Stop Test takes Test's place. Editing an engine offers Save, enabled without a test while only the name changed.

### Network Settings
**Settings > Network** sets how Quayside's own connections, the tools it runs, its engines and new containers reach the internet.
- **Proxy:** a segmented choice (System, Manual, PAC Script, Off). System and Off save on choosing; Manual and PAC Script open their fields (monospace inputs in a two-column grid that wraps to one, the skip list full width) and save with Save Proxy or Enter, with Undo Changes and a one-line note while unsaved. A platform that can't run a mode shows it disabled with the reason under the choice. Under the hint, one plain sentence groups the usual addresses by how they connect ("Docker Hub and GitHub Container Registry connect through proxy.contoso.com:8080."), with any fallback notes below it as warnings.
- **Test** reuses Trace a Request's step timeline and verdict banner: Find the proxy, then one step per address, each with a lamp, a one-line result and its time; the verdict carries the fix as an action (Sign In to Proxy…, Add This Certificate, Read About Relays). It tests unsaved fields when there are any, and the button says so (Test These Settings).
- **Certificates** are rows in a plate list: an expiry lamp (check, warning 30 days out, crossed when expired) with the word in its label, the name, "Root" or who issued it with the date, and a grouped SHA-256 fingerprint, with Copy and a Remove icon button that confirms by name. HTTPS inspection appears as its own row only when the network re-signs HTTPS, with a Not trusted lamp when nothing here trusts the authority.
- **Locked values** (managed settings) show a lock and "Set by your organization": a disabled choice, or a read-only field with the note as its description, so the field's name stays its label.
- **Engines** are rows in the same plate list, one per installed engine: the name with its lamp beside it (Applied, Not applied, Needs restart, Set elsewhere or Differs, Not supported, Not running, Couldn't check; each a shape and a word), then one sentence of what it pulls through, where to change it when Quayside only reads it, and notes with an info icon. The row's one action is Apply… or Restart Docker Engine…, with a Check again icon button. Apply… opens "What will change": an ordered list of every file written or removed and every command run (icon, verb, monospace target, one plain line), then an amber note when the engine restarts, naming the running containers that stop. Cancel is focused; the buttons are Apply Only and Apply and Restart, or Apply when nothing restarts. Restart from the row confirms by name. Rows read once when Settings shows them; nothing polls.
- **New containers** are two switch rows, off by default and lockable, whose hints say what containers get and what stays out (the proxy sign-in, Java's trust store). While either gives containers something, a manifest row lists each variable once (upper case) and the mount, monospace, with Copy. The Run dialog repeats it as a one-line note with a shield check under Environment variables.

### Registry Mirrors
**Settings > Registries > Mirrors** lists each registry's mirrors in the order Quayside tries them. Docker Hub's group is always there to add to.
- **A registry** is a group headed by its name, its host in monospace when the two differ, and the lock note when the policy sets it. Its mirrors are numbered plate rows: the URL in monospace with its lamp (Reachable, Plain HTTP, Warning, Can't connect, Not working; Checking while the check runs), the one-line health, what Quayside's reads found there ("Served 214 reads for Quayside, the last 2 min. ago", or "Skipped until 4:37 PM: …"), and an info note when Docker Engine skips it. Test is the row's button; Move up, Move down and Remove are icon buttons after it, and a locked registry keeps only Test. After a move, focus stays on the moved mirror's button, or its other arrow at the end of the list, so the keyboard can keep moving it.
- **Add a mirror** is a monospace field under each list with Test and Add beside it; Enter adds, the hint gives examples, and an error shows under the field until the next keystroke. Mirror Another Registry… opens a form dialog with Registry and Mirror.
- **Test** opens under its row, or under the field, and reuses Trace a Request's step timeline and verdict banner: connect, the registry API, then a small image the registry has. The verdict carries the fix as an action (Add This Certificate, Sign In to the host). Cancel Test while it runs; Test Again and Close Test after. A row that goes away cancels its test.
- **Mirrors in engines** reuses the Engines rows above, as the list "Engine mirrors". A read-only row adds the setting to paste, a monospace block with Copy. Apply… shows the file's diff between the list of changes and the command that has the engine read it again. That keeps containers running, so there's one Apply, and a row waiting for it offers Reload Docker Engine (or Restart Podman's Service) without asking.
- Health is read when the section shows and kept for 10 minutes; nothing polls.

### AI Assists
The assistant starts from facts Quayside already found and investigates with Quayside's own tools; it never replaces a check (docs/ai.md). While AI is Off, no assist exists anywhere; only the AI page says what it would do.
- **Where:** a quiet small button with a sparkles icon, placed with the fact it starts from and nowhere else: Diagnose on failed Activity jobs, a failed build's banner and a failed call in Diagnostics' call log (beside Report Bug, which opens a prefilled GitHub issue); Diagnose after a troubled container's status line (exited non-zero, out of memory, restarting, dead, or failing its health check) and in its row's menu; Diagnose after an Unhealthy, Init failed or partly running app's status line; Explain in an open error or warning log entry (those entries open when AI is on); Diagnose in a warning or failed trace verdict's actions; Fix with AI on a preflight problem or warning in an app's Checks tab (and on insights); and a sparkles icon button at the end of each row of an image's vulnerabilities (Explain). Improvement goals sit the same way: Optimize Dockerfile after a finished build's status line (and an image's, when Quayside built it), Harden This App after an app's status line, Free Up Space in Storage's header actions, and Why Is It Slow? under a running container's Stats charts. No floating button; open-ended questions go to Ask Quayside (below). The AI page gathers the assists, it doesn't replace them. Where there's no room inline (a row's menu, the palette), the same panel opens in a dialog.
- **Finding them:** while AI is on, the command palette opens with a section listing every assist on screen and the latest failed jobs. The AI page lists everything the assistant can look into right now (in Insights) and where each assist appears, and says "Ready · provider · model" once everything is set up; the first time AI is turned on, one toast points to Ask Quayside (Ctrl+J) and the Insights list.
- **The panel** opens inline below the facts (`useAssist` in `components/ai/Assist.tsx`; the panel itself loads on demand) and starts at once: title and Close. Each turn shows, in order: the follow-up question (right-aligned on a surface-2 plate), a compact timeline of steps (one line each: a chevron that turns when the step opens, a 14 px status icon, spinning while it runs, a check in ok, a cross in danger, a hand, ban or timer in warn, then plain words such as "Read the last 100 lines of logs from api"; a step with evidence is a disclosure that opens to the tool's name in mono and the redacted text it read; the first turn's first step, Started from what Quayside found, opens to one sentence on what was sent, the facts, and a folded Instructions; what the model said between steps sits in italic secondary ink), and under the step that asked, an **approval card** (a warn-soft plate with a warn-tinted hairline, danger-soft for deletions and file edits: the question in semibold, exactly what will happen, the diff for a file edit, "Nothing changes unless you approve", then Deny and Approve; the card takes focus when it appears, Deny comes first, and Approve stays disabled for 800 ms). Then the answer streams in as sanitized Markdown (images are dropped) inside a polite live region that's busy until it finishes; a status line says what's happening ("Waiting for you to approve or deny" while a card is open) and Stop ends it. A settled answer ends with the usage line and a Copy icon button. When the answer's last line is "Offer: …" (the assistant proposes changes it hasn't made), that line becomes an offer plate (surface-2, hairline, a wand icon in secondary ink): "Want Quayside to do this? …" in semibold, "Each change shows exactly what happens and waits for you to approve it" in tertiary ink, then No Thanks (quiet) and Do It (primary), which sends the go-ahead as a follow-up shown as "Yes, do it." The follow-up field (the same composer as Ask Quayside: text area, model picker, then the mic and Send, a small primary icon button with an up arrow named Send; while dictating, a five-bar level meter in danger ink sits left of Stop and follows the microphone's level, measured from its own stream) is last in the panel; in the dialog the conversation scrolls between the fixed header and the composer, and in the dialog and the dock it follows new output while you're at the bottom. With "Show each request before sending" on (off by default) it first shows the instructions and facts exactly as they'll be sent and Cancel / Send (Send focused). Errors say what to do, with Open AI Setup when a setting is missing. Close returns focus to the button.
- **Ask Quayside** (`components/ai/AskDock.tsx`, `lib/ask.ts` for its state, `lib/askContext.ts` for the page context): one conversation in a dock beside the page, never a modal. Entry: a quiet 28 px sparkle icon button right of the title bar's search (accent-soft with accent ink while the dock is open, `aria-expanded`), Ctrl+J, the AI page's Ask Quayside field, and the palette's Ask Quayside… and **Ask Quayside: ‹typed text›** (its own last section, only while AI is on and something is typed). While AI is off they lead to the AI page. The dock is the shell's third grid column (26rem, surface-1, hairline left and top) when the page keeps at least 30rem beside it, and lays over the page from the right otherwise (narrow windows, the full sidebar at 960px, large text; pop shadow, drawer layer); it stays mounted once opened so the conversation survives closing and navigating. Header: sparkles, **Ask Quayside** (semibold, small), New Conversation and Close as small quiet icon buttons. Before the first question: one line on what it can do, starter questions as quiet small sparkle buttons that wrap, then "Asking about ‹page or object›" in tertiary ink above the composer. After that it hosts the assist panel without its own header or plate (`data-docked`): the first question as the first turn's right-aligned plate, then the same timeline, approval cards, streaming answer (polite live region), and the composer pinned in the dock's footer with the same "Asking about" line. Focus moves to the field on open and back to where it was on close; Esc closes it when focus is inside.
- **Diffs** (an approval card's file edit, an MCP agent's file edit in its dialog, and Fix with AI's fallback edit blocks) show line numbers, a +/− sign and a hidden Added/Removed word per line, with green and red tints that only repeat them. A fallback diff adds Quayside's own verdict ("the finding is gone" or "still reports the finding") and Apply to compose.yaml behind a confirmation.
- **The AI page** (`#/ai`, Ctrl+I; Operate mode, not a showcase): the header carries a lamp and word (Off, Almost ready, Ready), then provider · model, then the MCP server's state. Off shows one honest paragraph, how many things it could look into right now, and the Provider choice that turns it on. Then **Ask Quayside** while AI is on (a large semibold heading, one line with Ctrl+J as keys, the same composer as Ask Quayside, starter questions as quiet sparkle buttons, and the folded "Where else the assistant appears"); while Off, the Off text and Provider choice stand in its place. **Insights** follow in both states, one list of what needs attention: patterns Quayside detects itself (no AI involved) together with what the assistant can diagnose that no insight covers, problems first. One plate of rows, each a severity lamp and word, a semibold title, kind and subject link in tertiary ink, what was seen, **Recommended:**, a "What Quayside saw" disclosure, then on the right the app's own step (a default button), Fix with AI (quiet, sparkles, only while AI is on), and Snooze for a Day and Dismiss as quiet icon buttons; a deep-linked row gets an accent edge; dismissed ones fold into a quiet "N dismissed or snoozed" toggle; empty is a calm check, "Everything looks healthy". Problems and warnings mark their container or app row with a small severity-tinted shape and word that links to the insight, and count on AI in the sidebar as a severity-tinted pill (a dot in the rail); info never marks or counts. A diagnose row uses the same row shape: its lamp or severity pill, the object as a semibold link (mono for an advisory ID), its kind in tertiary ink, one line of fact, then Read Answer (when there's an earlier answer) and its assist button; it has no Snooze or Dismiss, since it clears when the thing it's about does. Then **Recent sessions** (rows that open in place like the call log's, with the conversation's answers and follow-ups, the model disclaimer, Go to, Copy, Ask Again and Forget), **Provider** (the setup rows, as Settings rows: the provider spans the plate, the rest pair up with text above the control; folded by default once ready) and **Agents** (the server switch as a Settings row, then recent activity beside how to add Quayside to an agent and what agents can do; one column under 60rem). Settings keeps a single AI and Agents row that opens it, and Settings search finds it by AI, provider, model and MCP words.

### No Results
Every search or filter that comes back empty uses `NoResults` (`src/components/NoResults.tsx`): list filters, Explore, files, logs (container, app and build), tags, findings, settings, shortcuts, diagnostics, the Pull dialog and the command palette.
- A dashed "yard" sits where results would be: a faint dot grid fading out from behind a three-quarter shipping container drawn in the accent, doors swung wide on a shadowed, empty interior. A tumbleweed rolls out of it across the yard, then a long pause before the next; under reduced motion it just sits outside the doors. Everything is drawn from palette tokens, so it follows the theme and accent.
- A good-natured line first ("No cargo matches that manifest."), always followed by the plain fact: No images match “query”. The same query keeps the same line. Humor never replaces the fact.
- Then the way out: Clear Filter, plus context actions such as Try Quay.
- Narrow panes and menus fold it to one line (a container query, or `compact`). It's a status region, so the result is announced.

### Context Menus
The browser's context menu never appears. Right-click, Shift+F10 or the Menu key opens Quayside's own menu, styled like the "More actions" menus, at the pointer (or the focused element):
- Text fields get Cut, Copy, Paste and Select All; selected text gets Copy.
- A row's menu is its "More actions" menu: `ActionMenu` registers itself, so rows never drift from their ellipsis menu.
- Copy buttons offer their copy on their row or tile; endpoints offer Open and Copy Address; log lines offer Copy Line and the log view's toggles.
- Anything else shows nothing. Right-clicking elsewhere while a menu is open opens a new one there.
New surfaces register with `useMenuScope` or `useMenuResolver` (`src/lib/contextMenu.tsx`).

### File Explorer
One view at a time, like a single-pane Explorer: a folder's list, or one file open in place at full width. There is no folder tree and no Up button.
- The bar is Back plus a breadcrumb. It starts at the container or volume name, every crumb is clickable, and an open file is the last crumb. Clicking empty bar space (or Ctrl+L) edits the path, which can point at a file.
- Back returns to wherever you just were, folder or file. Previous/Next (`[` `]`) flip files without adding history, and Esc closes back to the folder.
- Focus always lands somewhere useful: the first row of a folder you enter, the row you came out of, or the open file.
- Clicking a folder opens it. Empty folders are muted, tagged "Empty", and inert.
- The list's header stays put while its rows scroll; the page itself never scrolls.
- An open file's header is one 26px row: icon and name, the view toggle, Copy/Download/Open, and a boxed pager (`‹ │ 3 of 9 │ ›`). Facts live in an editor-style footer: type, lines (as shown) or image size on the left; access, size and modified on the right.
- Access is plain language ("Owner only", "Anyone can edit", "Runnable · others can read"), with a per-audience breakdown and the raw mode in a tooltip.

### Debug shells
A container whose image has no shell gets a debug shell in its Terminal tab (`components/DebugShell.tsx`, `src-tauri/src/engine/debug.rs`).
- The choice takes the terminal's place: "This image has no shell" over Toolbox and Copy In as radio rows of one plate, like Settings rows. Each row says what it does to the container and which engines run it; one that can't work here is disabled with the reason, and the one Quayside suggests is tagged Recommended. Toolbox picks BusyBox or netshoot with a segmented control. Open Debug Shell is the primary action; when the image does have a shell, Use the Container's Shell goes back to it.
- Getting ready (pulling, downloading, copying) shows in the terminal's status line, and Cancel replaces Disconnect meanwhile. Nothing downloads before Open Debug Shell.
- An open debug shell keeps the terminal's toolbar and marks itself: the amber DEBUG chip, where the container's files are (`/target` through a toolbox, `/` with Copy In), and Tools, a popover of the commands BusyBox or netshoot brings. Its prompt starts with a magenta `debug`.
- A container's row menu (Debug Shell) and the command palette (Open Debug Shell in …) open the same choice, for running containers only.

### Containerize a Folder
`#/builds/containerize?path=…` (`pages/Containerize.tsx`, `src-tauri/src/craft/scaffold/`) turns a project folder into a Dockerfile, a .dockerignore and a compose.yaml on one page, top to bottom, without a wizard.
- **The spine:** an ordered list of steps (The project, Your choices, The files, Write the files, Build and run) joined by a hairline rail that fills with ok ink below each finished step. Each step's mark is its state: a check in ok ink when done, a dot in accent when it's next, an empty ring in tertiary ink when it's waiting; the heading carries the same word for screen readers. A step's one-line result sits after its title (the stack as a lamp, "Debian slim · port 3000", the check verdict), and its action sits at the end of the row. The page header holds Copy, Show in Folder and Read Again as icon buttons, then Choose Another Folder….
- **Facts** are tiles in the Detail Header style: an icon, the caps label, the value (mono for commands), and where it came from in tertiary ink ("from package.json", or "Quayside's default" when nothing said). Evidence is a two-column list of file and what it said; notes worth knowing before a build follow as quiet info banners.
- **Choices** are radio cards in one plate, each with the image in mono and one line of what it means; the chosen card takes the accent-soft fill. A folder with several .NET apps gets App first, cards of the same shape with each app's path in mono. Port is a mono field whose description says where the detected port came from, with Use ‹port› to put it back. Choosing drafts the files again, and the steps dim while it does.
- **Files** are tabs with a state tag after the name (New, In folder, Differs, Refined). The Dockerfile tab is the Dockerfile workbench itself: stages, then the text with lamps in the gutter beside findings in their list. compose.yaml adds Watch rules: what each rule does on save, in plain words.
- **Write the files** lists what's created; a file already in the folder gets a checkbox, Replace ‹file› with the draft, over its diff, and it's replaced only when ticked. Write Files is the step's primary action and disappears when nothing is left to write. Build and Run opens the app's graph while the build runs as an Activity job.
- **Refine with AI** (only while AI is on) is a quiet sparkle button at the end of The files' row; the assist panel opens under the tabs with the changes as diffs, Quayside's check of the result, and Use These Changes.

### Image Layers
An image's Layers tab, and Browse Files on an Explore tag, look inside an image without running or pulling it (`LayerBrowser`).
- **Left, the build:** every step in order, base first. Steps that made a layer show their number, the instruction with its keyword set apart (as on Builds), a short digest and a size bar; config-only steps (ENV, CMD) sit between them, muted and unselectable, tagged "No files". Arrow keys move the selection.
- **Right, the files:** This Layer (its own changes) or Everything Up to Here (the merged filesystem), a path filter and Name or Size order, over a virtualized tree (role `tree`, arrows, Home/End, Page keys, Left/Right to fold) that stays smooth at 50,000 files. Folders remember being open by path, so they stay open as you move between layers. Small single-layer views open fully expanded.
- **Change marks** are a shape and a word on a tint: Added (plus, green), Modified (dot, amber), Removed (minus, red, name struck through). A totals line counts files and bytes, and what this layer changed.
- **Files open in place** with the shared preview, like the file explorer: Back or Esc returns to the tree. Links offer Go to Target; removed files point to the layer that still carries them.
- **Background by default:** reading a local image (through the engine's `save`) or downloading remote layers is an Activity job with "Reading layer 3 of 7 · 45 MB" progress and Cancel; layers become browsable one by one as they're read. Local images under 1 GB read on their own; remote layers under 64 MB download when opened, larger ones ask first, showing the size.

### Compare
Two images side by side (`/images/compare?a=…&b=…`, a `remote:` prefix for a registry reference), from Compare With… on an image or Browse Files, or Compare with Previous Build on a build.
- **From and To** sit as two plates under the header, each with its name (mono), where it lives, platform, layers and size, and Change…; Swap is the header action. Until both are read, each side shows the same read or download note as the Layers tab.
- **Summary first:** tables of Setting | From | To, with a change mark (Added, Removed, Changed) on rows that differ and unchanged values in tertiary ink. Keyed lists (environment, ports, volumes, labels) show only what differs, with Show Unchanged; secrets stay masked until Show Secrets. Packages come right after the image table, grouped by type under heading rows with All / Added / Removed / Changed and a filter; until both lists exist, a short list says which image needs List Packages (or a pull, for a registry image).
- **Layers** line up base first; Shared uses a neutral square-equals mark, the rest the change marks. Each side's step links to that layer in its image.
- **Files** reuse the virtualized tree: folder headings (level 1, foldable) over their files (level 2), a change mark and size on each row, and "content, permissions" in tertiary ink on changed ones. Segmented All / Added / Removed / Changed carry counts. A file opens in place like the file explorer (Back or Esc returns): a text diff in the shared diff view, the usual preview for added or removed files.

### Logs
Container and app logs share one viewer (`Logs` in `components/LogViewer.tsx`) that reads each line before showing it. The engine side (`src-tauri/src/engine/logs.rs`) recognizes the format in the batching loop and sends structure, not text to re-parse.
- **Formats:** JSON (pino, Bunyan, Serilog CLEF with its message template filled in, ECS, slog, zap, logrus, the .NET JSON console, OpenTelemetry, journald, or any JSON with a level or message), logfmt, syslog (RFC 5424, RFC 3164, sd-daemon `<3>` prefixes), and plain-text conventions: the .NET console logger (its header and indented message become one entry), Python logging, nginx, glog, Redis, PostgreSQL, Spring and bracketed or leading level words. A level word in the middle of a sentence never counts. The toolbar names what it found ("JSON · Serilog"), with every format in its tooltip.
- **Entries:** a structured line shows its message, not the raw JSON. Stack traces (`at …`, `File "…"`, `Caused by:`, Go goroutine dumps, PostgreSQL DETAIL lines) fold into the entry above on the same stream and keep its level; the row says "+12 lines". A chevron, a click on the row, or Enter opens an entry: the trace, its fields as a key/value list, the raw line, Copy as JSON and Copy Line. Clicking a field value adds `key=value` to the query.
- **Levels** use the lamp vocabulary, shape plus word: Fatal (octagon), Error (crossed circle), Warning (triangle), Info, Debug (dashed), Trace. Error and warning rows carry a faint wash. The level filter is a multi-select segmented control (All, Errors, Warnings, Info, Debug) with counts; picking levels hides lines without one. Previous and Next Error (Shift+F8, F8) wrap around and mark the entry they land on with the accent.
- **Color:** ANSI styles arrive as runs over the plain text, so search and copy never see escape codes. The 16 standard colors map to `--ansi-0`…`--ansi-15` (4.5:1 on every palette's log surface; black and white become readable grays), 256-color and truecolor are drawn as written, and backgrounds are a tint so the text stays readable.
- **Query bar** (over the toolbar; `components/logs/QueryField.tsx`): a monospace field (Ctrl+F) whose text is colored by token as it's typed: fields in info, values and phrases in ok, a minus in danger, OR and AND in the keyword violet, time ranges in the data violet, operators and parentheses in tertiary ink. Where the query doesn't read, a wavy danger underline marks the span and one danger line under the bar says what to fix ("Add a value after status=.") and that the lines keep the last query that read; in forced colors the field shows plain text and the line carries it. Suggestions open in a listbox under the field (a combobox; arrows, Enter or Tab, Esc closes then clears): fields with how many entries have them, a field's common values, time presets. The help button opens examples as rows that try themselves. Saved, Summary, Rules (Labs), Copy and Clear follow the field and wrap under it in a narrow window. The query runs in the backend (`src-tauri/src/logquery`): words it looks for are marked in the lines, and the footer says "212 of 5,000 lines · queried in 3 ms". The query lives in the URL (`q`), so links from rules and insights open the tab with it.
- **Summary** (Summary toggles it, `summary=1`): a panel between the toolbar and the lines, capped at 16rem and scrolling, with how many entries match and the level legend, then three panes that fall to two and one column by the panel's width. Over time is stacked bars per step by level (errors at the base), a roving toolbar where arrows skip empty bars and Enter narrows the query to the bar's time; Top values is rows of a mono value, its count and an accent meter, each adding `field=value`; Spread is a tone-data mini histogram with min and max under it and p50, p90, p95 and p99 as dotted-underline buttons that add `field>=`. Each pane's field has a quiet picker when there's a choice.
- **Saved:** a popover of the app's or container's queries (an app's are shared with its containers), each its name over the query in mono, the one in the field on accent-soft, with a remove icon; a name field and Save sit under the list.
- **Rules** (Labs flag `log-alerts`): a bell, the word and the count, in danger while a rule fired in the last hour. The dialog lists the container's rules and its app's: the name, then the lamp and word (an eye and Watching in ok, a dashed circle and Waits for it to run, a bell and Fired in danger with the danger stripe and wash, a pause and Paused), the switch, edit and remove (an inline danger-soft confirm with Cancel focused); under it the sentence with the query in mono, what it follows, the webhook's host with how its last call went in ok or danger ink, and up to three firings with their time and View Logs. The editor is Name, the same query field with the tab's suggestions, Watch (this container or every container in its app) as a segmented control, Fire when as a segmented control with the count and minutes as small fields inside a sentence, a dry run over the tab's lines as one polite sentence, then the webhook: a switch, an HTTPS address field (only the host shows once saved, with Change Address), a switch for sending the matching lines, and Send Test with its result. A Kubernetes app's Rules says rules don't cover it yet. Settings > Alert rules lists every rule with Open Logs and its switch, or Turn On in Labs while the flag is off.
- Virtualization, follow, the line cap and the "earlier lines trimmed" note work as before; batches from several containers render once per frame, with a query set or not.

### Container Ops
Rename, Duplicate, Commit to Image and Export Filesystem follow Kill in a container's row menu, sit under More beside Edit… on its page, and lead the command palette while its page is open (`components/ContainerOps.tsx`). One the engine can't do stays in the menu, disabled, with "Not on <engine>", and leaves the palette. Rename and Commit are short form dialogs; Rename answers in place and keeps the dialog open with the engine's error, and Commit, Duplicate and Export run in Activity.
- **Duplicate shows the copy before anything changes.** A wide dialog scrolls under a footer pinned to its bottom edge. It holds the name, then each published port as `address:[host port] → port/protocol` with the port the original has, then each mount as a hairline row on surface-1 (icon, target, source) with Share | Copy | Empty on a named volume and a new-name field under Copy and Empty, and a warn note while a shared volume is written by a running original. **Comes along** is a compact manifest (stencil labels over mono values on surface-1, two or three to a row) and **Left out** a list with ban icons. The image shows once, under the title.

### Apps
A Compose project is an app. Apps come from Compose's container labels (so `docker compose` apps show up too) and from compose files opened in Quayside, which stay listed while stopped.
- Quayside runs apps itself with the engine's own commands, so they work on WSL Containers, which has no `compose`. It covers the everyday subset: image or build, ports, environment and env_file, volumes, networks with aliases, `network_mode` (including `service:<name>` sidecars), depends_on with health conditions, healthcheck, restart, resource limits, `.env` interpolation and profiles (skipped). Anything else is listed on the app as a skipped setting, never silently dropped.
- Containers, networks and volumes carry Compose's labels and names (`shop-web-1`, `shop_default`). Unchanged services are reused; a changed setting or a rebuilt image recreates the container.
- The list shows a status lamp for the whole app and a dot per service. Opening an app shows its services, all logs merged in time order with a color per service, and its compose file.
- Actions run as Activity jobs without opening the panel. While one runs, the status line shows the action and its latest step, and the controls wait.
- Remove takes containers and networks; volumes keep their data unless removed explicitly. Drop a compose.yaml or folder on the Apps page to open it.
- **Roles** come from the app model (docs/app-model.md): init steps (what others wait on to finish) and sidecars (sharing a main's network). Lists and lamps read them: an init step is Completed or Failed (exit N), not Exited, and gets a square dot; a sidecar follows its main in the Services table with "Shares web's network". The app lamp is Running once every main and sidecar runs and every init step completed; Init failed (red) names the step in the status line.
- **Checks** (preflight): Start and Apply Changes check the app first. Problems open a confirmation listing them as findings (Cancel is focused; Start Anyway goes ahead); warnings and notes never block. The Checks tab shows the latest run with Check Again, and its label carries a red triangle and count while problems remain. Findings reuse network diagnostics' list: lamp and word, what it means, Fix:, and a snippet to copy.
- **Storage** (apps and containers): a table of sources (a folder on this PC, a volume, an anonymous volume, or memory) with where each lands, who else mounts it, and flags for folders that are missing or empty. Folders open in Explorer, volumes open their page, and a volume's size is counted on request (Measure), since that reads every file.
- **Watch** (Compose `develop.watch`, docs/app-model.md): apps with rules get a Watch toggle among the header's secondary actions (pressed while watching; disabled with the reason until the app runs). While watching, the status line carries a lamp that links to the Watch tab: an eye and Watching, a spinner and what it's doing ("Rebuilding api…"), or a triangle while a watched folder is missing. The Watch tab lists the rules (service, action, path → target, what it skips) and the changes Watch made, newest first, as a live log: time, lamp, one sentence ("Synced 3 files to web in 41 ms"), the files, any error in full, and View Build for rebuilds, which also run in Activity. Failures toast wherever you are. Without rules, the tab explains develop.watch and offers Add Watch Rules: suggestions per service with a sentence on why each, a copyable `develop:` block and where it goes, and Add to compose.yaml behind a confirmation when Quayside can edit the file as text.
- **Portability** (`components/Portability.tsx`, the facts in `src-tauri/src/portability/facts.rs`): a row of engine chips under the header, "Runs on" then one pill per engine with a lamp and "Docker: ready" or "WSL Containers: 1 blocker" (the worst it found, every count in the tooltip). A chip for an engine this computer can't run has a dashed border; blockers and issues tint the border. The row wraps, never scrolls. Each chip opens the Portability tab on that engine: engine cards as one radio group (the chosen one in accent), that engine's findings in the shared list (lamp and word, what it means, Fix:, a snippet to copy), and a table of every setting against every engine, a lamp and a word per cell. Verdicts are Blocker (crossed circle, danger), Issue (triangle, warn), Not checked (question circle, idle) and Note (info); Not checked is for what nobody has verified, never a guess. Fixes Quayside can make open the dry-run diff dialog; after one, a success banner with Undo stays on the tab. Switching engines and Move use the same findings: a confirmation listing each blocker with its fix (Cancel focused, Switch Anyway or Move Anyway), shown only when something is in the way.
- **Dev containers** (docs/specs/w2-devcontainers.md): an app with a *Dev Container* origin chip, styled as the Kubernetes and Aspire chips with a folder-code glyph. With one container, its row shows what it's built from in mono instead of service dots (its container's name is made up), and its row button is Open in VS Code; Start, Stop, Rebuild…, Copy VS Code Command, Show in Folder and Remove… or Forget are in the menu. Its page's primary is Open in VS Code, with Stop or Start | Rebuild… beside it, and tiles for the folder, the devcontainer.json, what it's built from, the workspace inside and the container. Overview reads the devcontainer.json as sections: features with their options as tags, lifecycle commands in run order with when each runs (initializeCommand tagged This computer in warn), ports with how each is reached, extensions, then a summary grid.
- **A file's mistake, shown in place**: a danger banner says the line, then "Line n, column m:" and the problem as a sentence, then the lines around it in a numbered mono block on surface-1: the marked line on danger-soft and a danger caret under the spot on its own row (tabs kept, so the caret lines up). Show the File opens the file's tab with that line marked.
- **Rebuild** is the approval card, then the step timeline: the dialog lists what happens (an icon and a sentence each; a command that runs on this computer in warn, what stays in ok) and its one option, and when a tool is missing, a setup checklist in the step style (lamp, title, one line, a command to copy) with Check Again, Rebuild staying off. Running, it becomes Trace a Request's steps with Show Output, Cancel and Run in Background, and ends in an ok banner with Open in VS Code, or a danger banner with the output and Try Again. While the dialog is closed, the page carries the rebuild as an info banner with Show Progress, then a danger one with Show What Happened and Dismiss.

### Change timeline
The Timeline tab of an app or a container (Labs flag `change-timeline`, `components/Timeline.tsx`, loaded on first open) is a history, newest first, grouped under day headings (Today, Yesterday, then the date).
- **A row** is the time (seconds, tabular), a lamp in the shared vocabulary (a crossed circle for a crash or out of memory, a triangle for a kill or an unhealthy check, a dashed circle for created, a filled circle for started), a title that's a sentence ("Recreated api and worker", "Exited with code 3"), the service as a mono chip on an app's timeline, then who did it and the kind of change in small ink. Who did it is You, Watch, the agent's name, Assistant, Engine or Outside Quayside, each with its icon; Engine and Outside sit in tertiary ink, the rest in secondary. Crashes, running out of memory, unhealthy checks and failed actions carry the danger wash.
- **Folding:** the engine events an action set off fold under it ("7 engine events"), and three or more crashes of one container within 30 minutes fold into one danger row, "Crashed and restarted 4 times", with Since and how long.
- **Before it broke:** a problem names the last change anyone made in the two hours before it as a dotted-underline button, "2 min after recreated worker · You". It clears the filters if they hide that change, opens it, flashes it with the accent stripe for two seconds and moves focus to it.
- **Opening a row** (the title is the disclosure; Enter works) shows a facts list (when, who, how long, through which tool), then what it did (each container and why, "because its image changed"), old and new image IDs with Compare, a settings table, the compose diff in the AI diff view with masked values, and the engine events under it. Logs Around This opens a dialog of the container's lines a minute either side, virtualized, with the moment as an accent-soft marker row, Copy and Open Logs Tab; when the container was replaced since, the button is off and a line says why. Diagnose From Here (AI on) opens the assist for that moment.
- **Bar:** All, Changes and Problems as a segmented control, a filter field, "Recording since…", and Clear… behind a confirmation. Stretches when recording was off are a dashed rule with the dates. Show Older reads 200 more; past 200 rows the list virtualizes.
- **Off:** with the flag off the tab is absent; a link to it shows an empty state with Turn On in Labs (or, when policy holds it off, says so without a button), and how much Quayside still keeps, with Delete Recorded Changes….

### Explore
Explore (sidebar footer) browses public registries in the page; the Pull dialog stays the quick path.
- Tabs for Docker Hub, Quay, Microsoft and GitHub. The search box has focus on arrival; before you type, each registry shows popular repositories as cards. GitHub has no search, so it takes a user or organization and explains the `gh` scope it needs when it can't list packages.
- Results are cards: name, official badge, two lines of description, stars and pulls. Stale results dim while a new search runs.
- A repository page shows its publisher, stars, pulls and last update, whether it's already pulled, a link to the registry's page, the README rendered safely, and a Tags table (size, platforms, updated) with Pull, Run, Browse Files, View Manifest and Copy Reference. Sizes and dates a registry doesn't report are read from each visible tag's manifest and config (four at a time), showing a short shimmer until they arrive.
- **View Manifest** is a detail page for a registry document (`ExploreManifest.tsx`): crumbs back to the repository (and the index it came from), a hero naming the kind (Image index, Manifest list, Image manifest, Artifact), platforms or layers with their compressed size, and a green shield with **Verified** once the digest checks out; fact tiles for digest, media type, artifact type, subject, created, base, source and revision. Tabs: Platforms (index) or Layers (manifest), Referrers (kind as icon plus word: Signature, SBOM, Attestation, Artifact) and JSON. Digests in tables are short mono links with a copy button; in the JSON (the shared `JsonView` highlighter) every descriptor's digest is a dotted-underlined link that keeps its string color. Configs and small blobs open in the same page; DSSE envelopes add a Statement tab with the decoded payload, and binary blobs say so instead of showing bytes.

### Templates
Templates (`pages/Templates.tsx`, sidebar Workflows after Explore) launches services from a pinned catalog (docs/specs/w1-templates.md).
- **Catalog rows:** one folding `Section` per category, rows in the storage-row style: the icon well, the name (an App tag for a Compose template, "2 launched" once launched), the summary, the images in tertiary mono, then two stacked lamps, the processors in neutral ink (warn, "x64 only", when this computer can't run it) and the engine (ok "Runs on WSL Containers", or a ban and "Can't run here" with the reason under the text), the download size and **Launch…**, disabled with the reason when it can't run. The filter pins above the sections and keeps `?q=`.
- **Launched:** above the filter, while anything is launched or launching. A row is the icon, the launch name in mono, the template, its ports and age, a lamp that follows its containers (Healthy, Running, Starting, Unhealthy, Partly running, Stopped, Removed), **Connect** (toggles the connection panel under the row, `aria-expanded`), **Open** for a web page, and a menu with Show Connection, Open in Browser, Open Container or Open App, and Remove…. A launch in progress shows Launching and **Show Progress**; a failed one, Didn't launch, **Show What Happened** and Dismiss. `?launch=<name>` opens that launch's panel and scrolls to it, the row fading from info-soft; a template's id there (or `?template=<id>`) opens its Launch dialog.
- **Launch dialog:** 44rem. The template's icon, name and description, then one dot-separated line (engine, images, what it downloads). Name, checked as you type against names and volumes already here; ports as 7rem fields, with the container port, the port's name and which usual port was in use, empty meaning any free port; Keep data in a volume and Reachable from other devices as switches on the right (the second off, its line a lock in secondary ink, or a globe in warn ink saying when the template has no password); Credentials as a two-column list, with typed values such as an auth token as fields; a memory note; and licenses as a link line, or for a license to accept a surface-1 plate with the checkbox, the link and why Launch waits. Launch stays off until that box is ticked.
- **Progress:** the dialog becomes the step timeline of Trace a Request (lamp, number, title, summary, time; a download shows the transfer layer bars under its step; a stack's Compose output shows under Start), with Cancel and Run in Background. It ends in an ok banner (warn when it didn't say it was ready) and the connection panel, or a danger banner with the log lines, what Quayside took back, and Try Again, which keeps what was typed. A dialog on screen keeps the result's toast quiet.
- **Connection panel:** a surface-1 plate. Connect to the name, and Show Passwords; each connection string's label over its value in a mono field with a Copy icon button; the values as a two-column list; the ports as port pills; and one line with a lock (only this computer) or a globe in warn ink (other devices). Secrets read •••••••• until Show Passwords, and Copy reads the real value from the credential store without showing it.

### Kubernetes
Quayside's cluster, CPU and memory, and Helm (docs/specs/w2-kube-everywhere.md).
- **Set up dialog** (`KubeClusterSetup.tsx`): 44rem. The ship-wheel icon well, title and one line, then **Where it runs** as choice cards (`.choice`: a radio mark, a semibold title and a line or two; selected is accent-soft with an accent edge; one that can't run here is disabled with a ban and the reason in warn ink). The k3s version is a select whose options carry a support lamp (Supported in ok, Support ends soon in warn, End of life in danger), with the picked one's lamp under it. Agents is a segmented None / 1 / 2, ports are rows of `127.0.0.1:` and two 6.5rem fields, and the switches sit in one hairline plate. **What will change** is a surface-1 plate listing every download, container, volume, port and file with an icon each, and it dims while it's checked again. A problem shows as a warn banner and Set Up stays off.
- **Runs** (setup and upgrade) reuse Trace a Request's step timeline: lamp, number, title, the summary or the latest output line while it runs, and the time. Cancel and Run in Background while it runs; then an ok banner (warn when a step only warned), Open Cluster Browser and Done, or a danger banner with Try Again. Settings shows Setting up… and **Show Progress** while one runs in the background.
- **Settings rows:** the cluster's line says where it runs and its nodes; Kubernetes version is the support lamp with Upgrade… (choice cards for the versions it can move to); Run metrics-server is a switch that runs as a job; Helm says which helm Quayside uses, or offers Get Helm.
- **CPU and memory** in tables (`Usage.tsx`): the reading right-aligned in tabular figures, its share in tertiary ink when the whole is known, and a 3.5rem sparkline in accent with a dot on the newest reading. The line says first, now and highest in words for screen readers, and draws nothing until there are two readings. The columns sit right after Status and hide after Detail. A cluster without metrics gets an info banner: **Turn On** for Quayside's cluster, how to add metrics-server for another.
- **Helm release:** the object header (Releases back button, mono name, namespace, status lamp, chart and version) with Upgrade…, Roll Back… and Uninstall…; tabs for History (revision with a Current tag, a Roll Back icon button per earlier row; at the minimum window Chart stays and App version, Updated and Description fold away), Values (segmented Yours / Computed), Manifest and Notes. Without Helm, an info banner with Get Helm, and the change buttons stay off.
- **Change dialogs** are 56rem. Upgrade and Install edit values in a mono text area with Yours / Chart defaults, and a status line under it: a spinner while it checks, a shield in ok ink when the values fit, or the schema's problems in danger ink. **Review Changes** turns the dialog into the diff: the summary in semibold ("2 changed, 1 added"), then one disclosure per object with a change mark (Changed, Added, Removed, as Compare marks them), kind/name in mono, namespace and +/- counts; the first three open, and the rest draw their lines only once opened. Unchanged objects fold into one disclosure. Artifact Hub results reuse the Pull dialog's result rows.

### Compose to Kubernetes
`#/apps/<app>/kubernetes` (`pages/ComposeToKube.tsx`, docs/specs/w2-compose-to-k8s.md) shows a Compose app as Kubernetes objects on one page, opened from the ship wheel among an app's header actions, its row menu and the palette.
- **Hero:** crumbs Apps / app / Kubernetes, the title "‹app› for Kubernetes", then the lamp (a check circle and Ready to deploy in ok, a triangle and "1 to check" in warn, a spinner and Converting… or Deploying…, a crossed circle and Can't convert), the object count, the report in words and the namespace in mono. **Save as Kustomize Folder…**, then the primary **Deploy to ‹cluster›…**. Under it sit **Cluster** (Quayside's cluster first with its state, then kubectl's contexts in mono with their server) and **Namespace** (mono, its error inline), with one line on what the cluster means for images built here.
- **The report** is a folding section of groups by verdict (Check before deploying, Works differently, Left out, Kept as it is), each a hairline plate of rows: the lamp and word in a 6.5rem column (a triangle and Check in warn, two arrows and Changes in info, a ban and Left out in tertiary, a check circle and Kept in ok), the title in semibold with the Compose feature as a tag, why in secondary ink up to 76ch, the services as small mono chips that open their tab, and the choice as a select on the right whose options carry their hint, or why they're off. Under 46rem of page the select drops under the text, and under 30rem the lamp joins them. Jumping to a row focuses it and washes it accent-soft for 2 seconds. **Use Quayside's Choices** shows while any pick differs, and the sections dim while the app converts again.
- **Services and their objects:** a tab per service (a ban mark when it's left out); its image in mono, Built here, and its role in a sentence; the report's items about it as pill buttons with their lamp, which jump to the row; then two panes that wrap under each other when narrow: **In compose.yaml** and **In Kubernetes**, whose objects are pills (kind in tertiary, name in mono, the shown one accent-soft with an accent edge) over that object's YAML and the file it goes in. Code boxes are 28rem at most, scroll sideways as an editor does, and take focus.
- **Kustomize folder** is a hairline list of the files: an icon (a lock for secrets), the name in mono, what it holds, and Kept out of git on secrets.yaml, then `kubectl apply -k .` with Copy.
- **Deploy** is a 56rem dialog like the Helm change dialogs: a sentence on how the cluster checked the objects (a server-side dry run, or a namespace that isn't there yet), a warn banner whose items to check are links back to their rows, **What deploying does** as the step timeline's numbered rows with an icon each, then the shared object diff. While the cluster answers, a spinner line; when it doesn't, a danger banner with Try Again, and Deploy stays off. Deploying runs in Activity, and a workload that isn't ready in 3 minutes ends in a warn toast naming it.

### Security
Vulnerability scanning uses Trivy or Grype. Images are exported with the engine's own `save`, so scans work on every engine, including WSL Containers.
- **Scanners panel:** a row per scanner (Trivy by Aqua Security, Grype by Anchore). Each row shows its maker, a one-line strength, and its version and where it came from, or Get [name], which downloads the official release into Quayside's own folder, verified against the published SHA-256. Nothing is installed system-wide, and each copy can be removed from its row. A WinGet command is offered as an alternative. With both present, **Scan with** picks one (a preference); the scanning row carries the accent stripe and a Scans tag. If the preferred scanner is gone, scans fall back to whichever is installed.
- **Same findings, same IDs:** Grype reports language-package issues under their GitHub advisory (GHSA) ID with the CVE as related; Quayside shows the CVE when there is one, so both scanners' reports line up. In a side-by-side run on five images they agreed on the shared findings (all of Trivy's on node:22-alpine, 115 on python:3.12-slim). Trivy uses each distro's own severity ratings; Grype uses CVSS and so rates more findings high.
- Severity has one hue each (critical, high, medium, low), used for pills, chips and totals. Zero counts stay readable but drop their fill, so the eye lands on what matters; a clean image says "No known vulnerabilities" in green.
- The Security page lists every image riskiest first with its counts and last scan, totals across the fleet, and Scan or Rescan per image (Scan All in the header). Each image's Security tab has the counts, which fixes exist, a stale-report warning when the image changed, and every finding with a filter and severity chips.

### Image Updates
Whether a newer image is published under a tag, what taking it changes, who signed it, and taking it or rolling it back. Checks only ask registries when someone presses Check for Updates, or on the schedule Settings > Images turns on.
- **Updates column:** joins the Images table after Tag once anything has been checked, and hides first when space runs out. A lamp and a word: *Up to date* (check circle, ok), *Update available* (circled up arrow, info) with "published 3 days ago" under it, *Built here* (dashed circle) or *Can't check* (slashed circle; warn when a sign-in would fix it) with the reason in its tooltip. Rows without an answer yet spin *Checking…* while a check runs. The lamp of an update links to its Updates tab. **Has Update (n)** joins the list's segmented filter, and its empty state offers the check.
- **UPDATE chip:** a stencil chip in info ink on its soft tint, beside a container's image (Containers, a container's Image tile) and in an image's header status line; it opens the image's Updates tab. The Updates tab label carries a small circled arrow while an update waits, with "update available" for screen readers.
- **Updates tab:** a status line (lamp, "published … · checked …") with Check Again and the actions on the right: Update (Update Image Only when containers use it) and the primary Update and Recreate N Containers. Below it, Current and Latest stand as Compare's From and To plates, equal height: a stencil label, the digest as `sha256` then 16 hex in groups of four, the build date and platform, then size and layers, each with a copy button. A row of fact tiles follows (Download, Packages, Fixed, New, Settings), each a link into Compare; severity pills list only the severities present. Tiles shimmer while their part of the preview streams in, and say why when a part can't be known (no SBOM, no scanner).
- **Trust:** a Section with the lamp vocabulary on shields: Verified (check shield, ok), Signed (ellipsis shield, info), Didn't verify (crossed shield, danger), Not signed (slashed shield, warn), Notation and Not checked (question shield). The summary names the signer; the reason sits under it in secondary ink. Facts (signer, issuer, signed, transparency log, source, commit, builder, build date, workflow run) use the summary field grid, truncating with the full text on hover; log and run entries open in the browser. Attestations are tags with a small ok shield when signed. Expect a Signer… is a form dialog with Keyless or Public Key.
- **Roll back:** for 7 days after an update an info banner says when it was taken and until when the previous image is kept, with Roll Back. The kept image shows in the Images list with a pin mark whose tooltip says until when and for which update; its menu offers Stop Keeping… instead of Unpin.
- Update, Update and Recreate, and Roll Back run as Activity jobs with the layer-block pull progress, and recreating or rolling back asks first, naming the containers.

### Deploy
A guided flow, not a brochure: **Ship an app** walks five numbered steps on a rail, each lit as next, checked when done, or amber when it needs attention. (1) Get the Aspire CLI, detected with its version and install commands when missing. (2) Choose the AppHost folder (C#, TypeScript or Go). (3) Add a Docker Compose environment: `aspire add docker` plus one highlighted line per language. (4) Publish and run it here: Quayside runs `aspire publish` as an Activity job with a live tail, finds the Compose file it wrote, and **Run in Apps** opens it as an app named after the AppHost folder (tagged Aspire in the Apps list). (5) Deploy with `aspire deploy`. Targets and a note that Aspire's own Compose deploy needs Docker or Podman (Quayside's Apps runs the published file on any engine) sit beside the flow when the page is wide and below it when not. Code is highlighted like file previews and never wraps. The AppHost and last publish are remembered. Apps links back with Publish from Aspire….

### Builds
- A dashed drop strip sits under the list (and under the empty state) saying a Dockerfile or project folder can be dropped anywhere on the page, with Choose Dockerfile… and Choose Folder… for the same path without dragging. It lights up in the accent while something is dragged over the window.
Every build Quayside runs is kept in a history (newest 100) with its settings, steps, timings, cache hits and full log, so it can be read later and run again.
- The list shows the image, folder, status lamp, a cache meter ("5 steps · 4 cached"), duration and start time. A row opens the build; its menu has Build Again, Edit and Build Again…, View Log and Delete.
- A build's page has fact tiles, a step timeline (keywords set apart; the failed step opens on its own), the Dockerfile highlighted with the failing line marked, and the full log with a filter. While it runs, everything updates live and Cancel replaces Build Again.
- Drop a Dockerfile or a project folder anywhere on the Builds page: a dashed drop zone appears, and the Build dialog opens filled in. Nothing builds until you confirm.
- The Build dialog reads the Dockerfile it points at and offers its stages and build arguments as one-click suggestions.
- **Advanced** is a disclosure (chevron, `aria-expanded`) under the dialog's toggles whose label sums up what's set ("Builder multiarch, reads a cache from 1 place"). Opened, it indents behind a hairline: a Builder select, Read a cache from (a row per source: Folder | Registry segmented, the location in mono, Browse… for a folder, a remove button), and Save the cache to (Don't save | Folder | Registry | Inside the image, then the location and Every stage). Kinds the engine can't use stay in the row, disabled, with grouped ban-icon reasons under it, as Create a Network does. A problem in a folded Advanced opens it when Build is pressed.
- **Bake** (`/builds/bake?folder=&file=`) is a detail page: Bake *folder* as the title, a lamp with targets and groups, the files and how long the read took. Under the header, group chips (pressed for the current choice), the builder select and the two cache toggles, and a status line saying what the run builds, targets the chosen ones build on included. Tabs: Graph, Targets (a selectable table) and Variables. The graph uses the graph frame: targets in columns by what they build on, edges labeled "as *context*" when the context's name differs, chosen nodes outlined in the accent and nodes the run builds first dashed. Each node has a checkbox, its Dockerfile, first tag and chips (platforms, Cache); during and after a run the chips give way to the build signature's step track and the target's lamp word as a link to its build. The run's end is a banner: green with how much came from the cache, red naming the failed target and what built before it. Unsupported engines get an empty state with the reason and Build an Image….
- **Create a Builder** follows Create a Network's form (name, a segmented driver with one sentence on the chosen one, the driver's own fields, platform chips, two checkbox rows), then **What will change**: each command Quayside will run, in mono, with what it does. Create Builder swaps the form for the trace step timeline and its verdict banner; a failure after the builder exists offers Remove *name* and Change Settings beside Done. Builder rows end in an action menu (Use for Builds, Start or Stop, Inspect…, Copy Name, Remove…); builders a Docker context owns offer only what they can do.
- **BuildKit history** is a table under Builders with a builder select, Read again, Export All… and, on Docker Desktop, Import…. A record's dialog shows a lamp line, label/value rows (mono values, wrapping keys), the failing step as a red banner over its output and Dockerfile lines, and lists of what it started from and made.

### Save Points and Backups
A volume's Save Points and Backups tabs (`components/SavePoints.tsx`, `src-tauri/src/savepoints/`, docs/specs/w2-volume-backups.md).
- **Rows** are storage rows: an icon well that says why the save point exists (bookmark for one you took, refresh for Apply Changes, an arrow-up circle for an image update, sparkles for an agent, a counter-clockwise arrow for what a restore kept, a scan for one found on the engine), the relative time as the title with a Restored tag, the reason and how the containers were held in secondary ink, the note in italics, "Taken with …" for a group, then size and copy time on the right, Restore… and the row menu. A warn line with a triangle counts files whose extended attributes the copy didn't keep.
- **Holding containers** is a radio plate: Stop while copying (default, the safest for a database), Pause while copying (disabled with the engine's reason where pausing isn't supported), Keep running. With nothing running, a quiet line says nothing stops.
- **Restore** is an alertdialog with a danger Restore: what's replaced, the size and time it goes back to, who stops and starts, and "Keep a save point of what's there now", ticked, so every restore can be undone. Cancel has focus.
- **Automatic save points** announce themselves in a toast after the action, with Restore… deep-linking to the volume's tab and the restore dialog open (the whole group when there were several). A skipped volume warns with the reason and opens Settings. The tab's footer states the limits in one line with Change in Settings.
- **Backups** keep Back Up… as the tab's primary action with Import Backup… beside it, the schedule as its own row (lamp for the last run, Run Now, menu with Change…, Turn Off, Remove…) and recent backups below with size before and after compression. Destination is a segmented choice (A folder, A registry); a registry gets Check Access with an inline lamp. Encryption is one checkbox that reveals the passphrase kept for the volume or a new one, typed twice; typing clears a field's error so the form can submit again.

### WSL Disks and Memory
Storage's WSL disks and WSL memory sections, and Settings > WSL memory (`components/WslDoctor.tsx`, `components/WslConfig.tsx`, `src-tauri/src/wsldoctor/`, docs/specs/w2-wsl-doctor.md). Windows only; elsewhere the sections aren't drawn and Settings says WSL runs only on Windows.
- **Rows** are storage rows: an icon well for the kind of disk (container for a session, hard drive for a system disk, database for a data disk), the owner as the title with the kind in secondary ink and the distro in mono, a bar of what the file takes with what's used inside filled in info ink and what compacting frees hatched, then "used inside · to free" and the path. The size on the drive sits on the right with "on the drive" under it, and Compact… in a fixed-width action column, outlined when there's a gigabyte and a quarter of the file to free and quiet otherwise, so sizes line up row to row. Make Sparse… is a quiet secondary action under the path; disks Quayside leaves alone get Shrink It Yourself, a disclosure of numbered steps with copyable commands and a line saying Quayside never runs them.
- **Two looks:** sizes on the drive and VM memory show at once, read without starting a process; what's used inside fills in when the look into each running distro answers, with a skeleton bar and "Reading what's used inside…" meanwhile, and a status line under the list. Until then no row says a distro is stopped.
- **The plan** is a wide dialog: a one-line lede ("Frees about 13.5 GB. WSL Containers stops while it runs."), an info note when Windows will ask for administrator rights, an amber note naming each distro WSL's shutdown stops and which Quayside starts again, then the ordered steps with their commands in mono. Cancel has focus, and the buttons stay pinned while a long plan scrolls under them at the smallest window.
- **Memory** rows show what the VM holds on the right ("of this PC's memory"), a bar of it against its limit with the file cache hatched, and the running distros with what each uses. Memory is in binary units labelled GB, as Task Manager and `.wslconfig` write them. The `.wslconfig` rows reuse Settings' row markup; a change shows as a diff before Save, and Restart WSL… is an alertdialog with a danger button.

### Energy Estimates
A container's Stats tab and the status bar, with the `energy` flag on (`components/EnergyStats.tsx`, `components/EnergyStatus.tsx`, `src-tauri/src/energy/`, docs/specs/w3-energy.md).
- **Estimates say so.** Every watt figure is labelled: a chart's caption ends in "(estimated)" unless the OS measured it, popover figures start with "About" or end in ", measured", and the line under the charts names the model or the measured source, and why nothing is measured when that's so. Battery shares follow "at this rate" on the Stats tab.
- **Charts** reuse the Stats chart, two to a row under the CPU, memory and network charts, one to a row below 32rem, so their notes don't wrap at the smallest window. The container's chart comes first; its engine's processes sit beside it with how much of them this container is.
- **The status bar note** appears only on battery and only while an engine is busy with no container running: a battery glyph and "Docker Engine busy while idle" in warn ink, after the engine's state. Its popover is a dialog headed "Energy on battery" with the battery's draw and charge, then one row per engine (name, lamp, what its processes do, figures, a sparkline), the source line, and Open Insight when the insight is there. On mains power the status bar says nothing about energy.

### Transfer Progress (signature)
Pulls and pushes stack one thin bar per layer (short ID, bar, then bytes moved, phase and size, or a check), so a slow layer stands out; finished layers fade, and long images scroll inside a fixed height. Builds use one 6px track split into a segment per step. A file being written, such as an export, is that track as one segment filled by bytes written against the size the engine expects; it holds under 100% until the job ends, since the size is an estimate, and slides while there's no size. Waiting segments are empty, downloading or running ones fill in a soft accent, extracting ones are nearly full with a light passing over them, done ones are solid accent, cached steps are faded, and a failed step turns red. Overall percent sits above the bar, with bytes moved when the engine reports sizes. Toasts are plates with a lamp edge in their tone, the icon in a tinted well, and a thin rail along the bottom that runs down their time and holds while you hover or focus the stack (failures stay until dismissed, so they have none). They're up to 26rem, narrower in small windows. While a list's selection bar shows, toasts stack above it. The Activity panel is 30rem, and while it's open, toasts step aside to its left instead of landing underneath it.

## Do's and Don'ts

### Do:
- **Do** pair every status color with a lamp shape and a word.
- **Do** keep monospace for identifiers, references, ports, commands, logs and JSON.
- **Do** show a pointer on everything clickable. A zero-specificity `:where()` rule in `app.css` covers buttons, links, tabs, menu items, options, toggles, sortable columns and any React Aria pressable (including actionable rows). Only override it on purpose: `text` for fields, `help` for explanations, `default` for disabled or inert items.
- **Do** keep controls in one bar the same height: 32px in toolbars, 26px inside compact headers.
- **Do** confirm destructive actions by naming the object and what is lost.
- **Do** keep tables dense and sortable; use the URL for filter, sort and tab state.
- **Do** give every interactive surface a context menu with its real actions.

### Quality bar (every change)
A change isn't done until all of these hold:
1. **Tokens only.** No raw design values; `pnpm test` (which runs `tokens.test.ts`) passes.
2. **Verified live.** Checked in the running app in light and dark, at the default and compact densities, and for any state it touches (empty, loading, error, long text).
3. **No layout surprises.** Nothing shifts, clips or scrolls out of place: structural boxes use `overflow: clip`, search stays pinned, and a window at the minimum size still works.
4. **Accessible.** Keyboard reachable with a visible focus ring, labeled for screen readers, 4.5:1 text contrast, honors reduced motion and forced colors (axe clean).
5. **Pointer and copy.** Every clickable thing shows the pointer; copy is short and plain, says what happened or what to do, and never blames.
6. **Documented.** DESIGN.md describes the pattern, so the next screen follows it.
### Don't:
- **Don't** use cards as page structure or show hero metrics.
- **Don't** add kicker/eyebrow labels above headings, or colored side borders on alerts.
- **Don't** use the accent on inactive states, or for decoration.
- **Don't** let a box that must never scroll use `overflow: hidden`: focus, `scrollIntoView` and find-in-page can still scroll it, which once slid the whole shell up and left a bare band below. Use `overflow: clip`. Keep `hidden` only where a scroll is deliberately caught (the graph turns it into a pan). Labels that wrap React Aria's visually hidden inputs are their containing block, so those inputs never land far from their control.
- **Don't** add motion that doesn't explain a state change or a move between places; transitions are 90–320ms and drop to zero under reduced motion.
