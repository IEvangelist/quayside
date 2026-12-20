---
title: Accessibility
description: Quayside's WCAG 2.2 AA target, Windows high contrast, keyboard and screen reader support, and the settings for text size, density and motion.
share: Built for the keyboard, Narrator and high contrast
---

Quayside targets WCAG 2.2 AA in every palette, in both light and dark themes. It aims to work from the keyboard alone, with Narrator, or with a Windows contrast theme, and it shows status with shapes and words as well as color. The settings that change how it looks and moves are in [Settings](/docs/settings) > Appearance (<kbd>Ctrl</kbd> <kbd>,</kbd>).

::shot settings-appearance | Appearance settings, where theme, palette, text size, density and motion live

## Contrast and color

Each palette is chosen to pass WCAG AA text contrast in both themes, and each accent color to pass 4.5:1 as text on every palette's surfaces. The **High Contrast** palette draws stronger rules and full-strength text if you want more contrast without changing Windows itself.

Quayside's accessibility check (`npm run a11y`) runs axe against the WCAG 2.2 A and AA rules in a running copy of the app. It visits the main pages, a container's logs, terminal, files, stats and inspect tabs, and an app's and an image's details, in the light and dark themes, and fails on any violation. `npm run a11y:demo` runs the same rules on the demo with no engine needed, on every page, every tab, the Build dialog, the Ask panel, the engine list and the agent approval dialog. Neither is part of the automated build, so they're run by hand.

## Windows high contrast

With **Theme** set to **System**, Quayside follows Windows, including its contrast themes. When a contrast theme is on, Quayside hands every color role to the Windows system colors: backgrounds, text, lines, focus and selection all come from your theme, and shadows are dropped. Status colors become the text color, so the lamp's shape and word carry the meaning.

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

## Text size and density

**Text size** offers **Small** (90%), **Default**, **Large** (110%) and **Larger** (120%). It scales text, spacing and controls together, so layouts keep their proportions. **Density** switches between **Comfortable** and **Compact**, which fits more rows on screen and hides secondary details in each row. Your **Interface font**, **Code font** and **Reading font** can each be any font installed on your PC.

## Motion

**Motion** set to **System** follows the **Animation effects** setting in Windows. **Reduce** turns motion off in Quayside whatever Windows says. Either way, under reduced motion page transitions, spinners, glowing lamps and other animations stop, and changes happen at once.

## Keyboard

Every page and action is meant to be reachable from the keyboard, and the [command palette](/docs/command-palette) (<kbd>Ctrl</kbd> <kbd>K</kbd>) reaches every page and the common actions. Focusable controls show a visible focus ring. Some keys that help when you don't use a mouse:

| Keys | Does |
|---|---|
| <kbd>Tab</kbd> past the title bar | Reaches **Skip to content**, which moves focus past the sidebar to the page |
| <kbd>?</kbd> or <kbd>Ctrl</kbd> <kbd>/</kbd> | Lists the shortcuts, including the ones for the page you're on |
| <kbd>Shift</kbd> <kbd>F10</kbd> | Opens the context menu for the focused row, item or text field |
| <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>F</kbd> | Focus mode on a detail page. The header folds away and leaves the tab order, so <kbd>Tab</kbd> reaches the content sooner. <kbd>Esc</kbd> brings it back |
| <kbd>F6</kbd> | Moves focus out of a container's terminal |
| <kbd>Ctrl</kbd> <kbd>B</kbd> | Collapses or expands the sidebar |

::shot shortcuts-sheet | The Keyboard Shortcuts sheet, grouped by where each shortcut works

See [Keyboard shortcuts](/docs/keyboard-shortcuts) for the full list.

## Screen readers

Narrator support is a design goal. Controls, icon-only buttons, tables and dialogs have accessible names, and each lamp's word is read out with it. The status bar's recent log, for example, is named "Recent log, 2 new failures" when two calls have failed since you last opened it. Progress bars describe their state in words, such as how many layers of a pull are done, and output that updates while you wait, like an Aspire publish on the Deploy page, is announced as it arrives.

## Reporting an accessibility bug

Select the bug icon in the title bar, or **Report a bug** in Settings > About. Both open a GitHub issue with your Quayside version, engine and system details filled in. Say which screen reader, Windows contrast theme, palette or text size you were using, which keys you pressed and what you expected to hear or see.
