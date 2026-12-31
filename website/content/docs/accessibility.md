---
title: Accessibility
description: Quayside's WCAG 2.2 AA target, Windows high contrast, keyboard and screen reader support, and the settings for text size, density and motion.
share: Built for the keyboard, Narrator and high contrast
---

Quayside targets WCAG 2.2 AA in every palette, in both light and dark themes. It aims to work from the keyboard alone, with Narrator, or with a Windows contrast theme, and it shows status with shapes and words as well as color. The settings that change how it looks and moves are in [Settings](/docs/settings) > Appearance (<kbd>Ctrl</kbd> <kbd>,</kbd>).

::shot settings-appearance | Appearance settings, where theme, palette, text size, density and motion live

## Contrast and color

Each palette is chosen to pass WCAG AA text contrast in both themes, and each accent color to pass 4.5:1 as text on every palette's surfaces. The **High Contrast** palette draws stronger rules and full-strength text if you want more contrast without changing Windows itself.

Here is the Containers page in each palette. Switch this site between light and dark to see both themes, and select a palette to enlarge it and step through the others.

::palettes

Quayside's accessibility checks run axe against the WCAG 2.2 A and AA rules. `pnpm a11y` checks a running copy of the app in the light and dark themes. `pnpm a11y:demo` checks the web demo instead: every page and tab, the dialogs, menus and popovers, the Ask Quayside dock, streamed AI answers and approval cards, in light, dark, high contrast, reduced motion, 200% text, the smallest window with compact density, and a pseudo-locale whose text runs a third longer. Beyond axe it checks that every control shows a pointer, that each of the first 30 stops Tab reaches on a page shows a focus ring that nothing covers, that nothing overlaps or runs off the window, and that tables keep chips and badges whole. CI runs `pnpm a11y:demo` on every change to the app's interface, and `pnpm a11y` is run by hand. The [accessibility conformance report](/docs/accessibility-conformance) answers each WCAG 2.2 Level A and AA criterion from these checks, and says where Quayside falls short.

## Windows high contrast

With **Theme** set to **System**, Quayside follows your OS's light or dark setting and, on Windows, its contrast themes. When a contrast theme is on, Quayside hands every color role to the Windows system colors: backgrounds, text, lines, focus and selection all come from your theme, and shadows are dropped. Every focus ring becomes an outline in your theme's highlight color, and the selected row, layer, file or Settings section gets one too. Status colors become the text color, so the lamp's shape and word carry the meaning.

## Status without color

Status is always a lamp shape plus a word:

| Shape | Means |
|---|---|
| Filled circle | Running, or an engine that's ready |
| Check circle | Healthy |
| Hollow circle | Exited, or a stopped engine |
| Dashed circle | Created, or not installed |
| Pause bars | Paused |
| Spinning arc | Starting or restarting |
| Triangle | Unhealthy, or needs attention |
| Crossed circle | Dead, failed or not responding |

An app's graph marks each network's dots with the network's letter as well as its color, and its legend pairs each letter with the network's name.

## Tooltips and dragging

A tooltip stays while the pointer is on its control or on the tooltip, or focus is on its control, even while a log scrolls beside it. <kbd>Esc</kbd> closes it without moving the pointer or focus.

Anything you can drag also works with clicks or keys:

| Instead of dragging | Use |
|---|---|
| A column's edge | Right-click the column header, or press <kbd>Shift</kbd> <kbd>F10</kbd> on it, for **Wider**, **Narrower** and **Fit to Content** |
| The Ask Quayside panel's edge | **Dock width** in the panel's header, for **Wider**, **Narrower** and **Default Width** |
| A graph's canvas | **Pan left**, **Pan up**, **Pan down** and **Pan right** in the graph's toolbar, or the arrow keys |
| An app or container onto another engine | **Move Here** on its row on the Engines page |
| A file onto Apps or Builds | **Open Compose File…**, **Open Dev Container…**, or choosing a Dockerfile or folder |

## Text size and density

**Text size** goes from 90% to 200%, with 100% the default. It scales text, spacing and controls together, so layouts keep their proportions, and every page is checked at 200% in a 1920 by 1080 window without anything cut off or overlapping. **Density** switches between **Comfortable** and **Compact**, which fits more rows on screen and hides secondary details in each row. Your **Interface font**, **Code font** and **Reading font** can each be any font installed on your PC.

## Small windows

Quayside's window can be as small as 960 by 640. Below 760 pixels tall, the room goes to what you're using:

- The sidebar's rows get shorter, so more pages fit, and every group keeps its heading and first two pages in view. **More** holds the pages that still don't fit: 3 of the 16 at 960 by 640, with no [Labs](/docs/labs) pages on.
- Detail pages fold their facts into one line under the header, which opens them, so the tabs start higher and a container's log shows its newest lines without scrolling (see [Container details](/docs/container-details#the-header-and-facts)).
- Focus mode, <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>F</kbd>, gives a tab the whole page, and each tab remembers it.

::shot small-window-more | The sidebar in a 960 by 640 window, with More holding the 3 pages that didn't fit

## Motion

**Motion** set to **System** follows your OS's reduce-motion setting (**Animation effects** in Windows). **Reduce** turns motion off in Quayside whatever the OS says. Either way, under reduced motion page transitions, spinners, glowing lamps, a terminal's blinking cursor and other animations stop, and changes happen at once. An open terminal follows a change to either setting straight away.

## Live updates

Lists, lamps and charts update in place while their page is open: the Stats tab samples a container every 3 seconds, and the Engines page reads each running engine every 10. To hold them still while you read, choose **Pause Live Updates** in the [command palette](/docs/command-palette) or beside the Stats tab's charts or the Engines page's tiles. Nothing reads an engine on its own while they're paused, and the status bar says **Live updates paused** with **Resume** beside it. What you do in Quayside still updates what it changes, and a page you open still loads once. **Resume** catches up with what changed meanwhile.

::shot a11y-gaps-1-paused | The Stats tab with live updates paused: the charts hold still, the foot says when they were paused, and the status bar offers Resume

## Requests that wait for you

An agent's request through the [MCP server](/docs/mcp-server#changes-ask-you-first) and the assistant's [approval cards](/docs/ai#inside-the-assistant) count as Deny when nobody answers for 2 minutes. With 20 seconds left, each says so, once, to a screen reader as well, and shows **More Time**, which adds 2 minutes. More Time works 10 times on one request, and the agent or the assistant waits for the new deadline.

::shot a11y-gaps-1-more-time | An agent's request with seconds left: the warning counts down, with More Time beside it

Toasts that close on their own stay 6 seconds and wait while the pointer or focus is on them. Each is kept in Activity's **Notifications** tab, with its button for as long as the button does what it says. A button that stops working, such as **Tag…** once you've left the image's page, gives way to a line saying why.

## Keyboard

Every page and action is meant to be reachable from the keyboard, and the [command palette](/docs/command-palette) (<kbd>Ctrl</kbd> <kbd>K</kbd>) reaches most pages and the common actions. Focusable controls show a visible focus ring. Some keys that help when you don't use a mouse:

| Keys | Does |
|---|---|
| <kbd>Tab</kbd> past the title bar | Reaches **Skip to content**, which moves focus past the sidebar to the page |
| <kbd>?</kbd> or <kbd>Ctrl</kbd> <kbd>/</kbd> | Lists the shortcuts, including the ones for the page you're on |
| <kbd>Shift</kbd> <kbd>F10</kbd> | Opens the context menu for the focused row, item or text field |
| <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>F</kbd> | Focus mode on a detail page. The header folds away and leaves the tab order, so <kbd>Tab</kbd> reaches the content sooner. <kbd>Esc</kbd> brings it back. Each tab remembers it |
| <kbd>F6</kbd> | Moves focus out of a container's terminal |
| <kbd>Ctrl</kbd> <kbd>B</kbd> | Collapses or expands the sidebar |

::shot shortcuts-sheet | The Keyboard Shortcuts sheet, grouped by where each shortcut works

A few shortcuts are one key without <kbd>Ctrl</kbd> or <kbd>Alt</kbd>: <kbd>?</kbd> anywhere outside a text field, and, while their part has focus, <kbd>[</kbd> and <kbd>]</kbd> in a container's files, <kbd>H</kbd> in an image's file tree, and <kbd>+</kbd>, <kbd>-</kbd>, <kbd>0</kbd> and <kbd>1</kbd> on a graph. If you use speech input, or press keys by accident, turn off **Single-key shortcuts** in [Settings](/docs/settings#keyboard) > Keyboard. Then those keys do nothing, <kbd>Ctrl</kbd> <kbd>/</kbd> still lists the shortcuts, <kbd>Alt</kbd> <kbd>H</kbd> still shows a path's history, and the buttons beside a file and a graph do the rest.

See [Keyboard shortcuts](/docs/keyboard-shortcuts) for the full list.

Every page sets the window's title, so a screen reader and Windows' task switcher name it: "Containers · Quayside" on a list, and the object first on a detail page, as "shop-api-1 · Container · Quayside".

## Screen readers

Narrator support is a design goal. Controls, icon-only buttons, tables and dialogs have accessible names, and each lamp's word is read out with it. The status bar's recent log, for example, is named "Recent log, 2 new failures" when two calls have failed since you last opened it. Progress bars describe their state in words, such as how many layers of a pull are done, and output that updates while you wait, like an Aspire publish on the Deploy page, is announced as it arrives.

A log is a tree grid: <kbd>↑</kbd> and <kbd>↓</kbd> move line by line, and each line is read as its level and message, with whether its details are open. <kbd>→</kbd> or <kbd>Enter</kbd> opens a line's details and <kbd>←</kbd> closes them; <kbd>F8</kbd> and <kbd>Shift</kbd> <kbd>F8</kbd> jump between errors and say which one you're on. New lines streaming in aren't read out. A network trace announces each step as it finishes, then the verdict. An image's file tree is a tree, read with each item's change and size; <kbd>H</kbd> or <kbd>Alt</kbd> <kbd>H</kbd> opens a file's history. AI answers stream in silently and are read once they're complete, with "the answer is ready". When the assistant asks before changing something, its approval card takes focus and reads what will happen, with Deny first.

## Reporting an accessibility bug

Select the bug icon in the title bar, or **Report a bug** in Settings > About. Both open a GitHub issue with your Quayside version, engine and system details filled in. Say which screen reader, Windows contrast theme, palette or text size you were using, which keys you pressed and what you expected to hear or see.
