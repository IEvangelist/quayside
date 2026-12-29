# Accessibility gaps from the conformance report

Backlog id `a11y-gaps`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [w5-vpat](w5-vpat.md), and the `w5-i18n-*` shards, whose files it changes |
| Touches | `src/App.tsx` and the detail pages (titles), the keyboard shortcuts and their setting, `src/components/Tooltips.tsx`, `src-tauri/src/mcp/confirm.rs` and the approval card, Activity's Notifications tab, the Stats tab, `src/components/Terminal.tsx`, `src/lib/i18n.tsx`, `src/components/AddRemoteEngine.tsx`, `src/components/RunDialog.tsx`, saved log queries, the app graph, `src/lib/list.tsx` (column widths), the Ask dock, the command palette |

Why: the [conformance report](../../website/content/docs/accessibility-conformance.md) answers WCAG 2.2 A and AA for 0.12.0, and [accessibility.md](../accessibility.md#results-0120-december-2026) lists the gaps it found that no audit mode catches. Each gap below has a fix in the app. Reflow (1.4.10) stays as it is: the smallest window is 960x640 by design, and the report says so.

## Page titles (2.4.2)

Apps, Builds, Explore, Kubernetes, Deploy, Security and Engine compatibility have no entry in `titles` in `src/App.tsx`, so their window title is only "Quayside". A detail page names the kind of object without naming which one.

- Every route has a title, through `t()`. A test walks the routes in `App.tsx` and fails on any whose title falls back to "Quayside".
- A detail page's title starts with its object's name, such as the container's, before the page's own title.

## Single-key shortcuts (2.1.4)

`?` opens the shortcuts sheet whenever focus is outside a text field, and it can't be turned off or remapped. `[` and `]` in the Files tab act while focus is on no control.

- A setting, on by default, turns off every shortcut that is one character without a modifier. It sits with the other keyboard settings, and the shortcuts sheet says where.
- `[` and `]` act only while focus is in the Files tab's tree.
- Tests: with the setting off, `?` opens nothing; `[` with focus outside the tree does nothing.

## Time limits (2.2.1)

The MCP confirmation and the approval card count as Deny after 2 minutes (`CONFIRM_TIMEOUT` in `mcp/confirm.rs`), and nobody can extend that. Activity's Notifications tab keeps a toast's text but drops its button.

- With 20 seconds left, the confirmation and the card say so through their live region and show **More Time**, which adds 2 minutes and works at least ten times. `confirm.rs` owns the deadline, so the window asks it to move, and the agent's call waits for the new one.
- A notification keeps its button in the Notifications tab while its action still applies. After that, the tab says why the button is gone.
- Tests: Rust for a moved deadline, its cap, and an answer that arrives after the first 2 minutes; DOM for the warning and the button; a flow that extends a confirmation and then allows it.

## Content that moves or updates (2.2.2)

Lists and the Stats tab's charts update in place with no way to pause them. A terminal's cursor blinks unless the OS asks for reduced motion, whatever Quayside's own **Motion** setting says.

- **Pause Live Updates**, in the command palette and as a button where charts update, stops the page's polling and chart updates until **Resume**, and the status bar shows it's paused. The polling budget test counts no reads while paused.
- The terminal's cursor follows **Motion**: Reduce stops the blink.

## Hover and focus (1.4.13)

`TooltipLayer` closes a tooltip on any click and any scroll elsewhere, such as a followed log scrolling, while hover or focus is still on its control.

- A tooltip stays while the pointer or focus is on its control or on the tooltip. It closes on Escape, when both leave, or on a click on its control.
- Tests: a scroll in another element and a click elsewhere leave it open; Escape closes it.

## Language of the page and its parts (3.1.1, 3.1.2)

With Preview languages on, a language that isn't translated yet sets `lang` to itself while the text stays English, and English shown inside a translated page isn't marked as English.

- `lang` is the chosen language only once its catalog has translations; until then it stays `en`.
- `<T>` renders a message that falls back to English in a `span` with `lang="en"`. `t()` returns a string and can't mark it, so the report keeps 3.1.2 at Partially Supports for that text and says why.

## Input purpose (1.3.5)

Add Remote Engine's **User** field turns autocomplete off. It gets `autoComplete="username"`.

## Labels (3.3.2)

The Run dialog's port, variable and mount rows show only a placeholder, which goes away as you type. Each column gets a visible label above its rows, and each field takes its accessible name from that label and its row's number.

## Error prevention (3.3.4)

Removing a saved log query happens at once, with no confirmation or undo. It shows **Undo** for 10 seconds, and Undo puts the query back where it was.

## Color and structure (1.4.1, 1.3.1)

An app graph's network dots differ only by color, name their network only on hover, and are hidden from screen readers.

- Each dot carries a mark besides its color (its network's initial or a shape), the legend names each network in text, and a service's node names its networks to screen readers.

## Dragging (2.5.7)

A column's width, the Ask dock's width and a graph's position move only by dragging.

- A column's header menu gets **Wider** and **Narrower**, the Ask dock gets a width menu, and a graph gets pan buttons beside its zoom buttons. Each works with one click and from the keyboard.

## Multiple ways (2.4.5)

Sandboxes and Windows containers aren't in the command palette. Each gets a Go to entry, shown under its flag.

## Checks and docs

- A flow for each fix in `e2e/flows/a11y-gaps.mjs`, with its a11y routes, plus the DOM and Rust tests above.
- Performance: nothing new polls, Pause Live Updates reads nothing while paused, and startup JavaScript stays under 900 KB.
- Text people read goes through `t()` (docs/localization.md).
- Each fixed criterion's row in the conformance report, the gap list in docs/accessibility.md, the docs pages that describe each changed control, and one CHANGELOG entry under `## [Unreleased]`.
