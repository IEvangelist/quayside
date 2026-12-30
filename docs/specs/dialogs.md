# Dialogs that fit their content and the window

Backlog id `dialogs`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | None |
| Touches | `src/components/ui.tsx` (`ConfirmDialog`, `FormDialog`), the `.modal` and `.dialog` rules in `src/styles/app.css`, every component that builds its own `ModalOverlay`, the bulk confirmations behind the selection bar (Containers, Images, Volumes, Networks), `DESIGN.md` |

Why: a dialog is 30rem wide (44rem with `modal-wide`) at every window size, so a 1920 px window shows a narrow box in the middle of empty space. The whole modal scrolls, so in a tall dialog the title and the buttons scroll out of view. A long unbreakable value, such as a volume's 64-character name, widens the content until the modal scrolls sideways. Bulk confirmations join every name into one sentence: "Delete 8 volumes?" is a paragraph of hashes that runs past the dialog's edge, with "and 4 more" and the warning lost at its end.

## Size

- Three widths, chosen by a class on `.modal`, each growing with the window up to a cap and never wider than the window minus the overlay's padding:
  - compact, for confirmations and one-field dialogs: `clamp(28rem, 36vw, 40rem)`;
  - wide, for forms (today's `modal-wide`): `clamp(36rem, 56vw, 60rem)`;
  - full, for explorers, diffs, logs and release notes: `clamp(40rem, 80vw, 88rem)`.
- The custom widths (explorer, shortcuts, update, Compose to Kubernetes, Helm, policy, organization preview, remote engines, palette) move to one of the three, unless one has a reason to differ, which a comment says.
- Height follows the content, up to the window minus the overlay's padding.

## Structure

- Every dialog has a header (its title, and an optional one-line description), a body, and a footer (its actions, the primary rightmost, with optional status text on the left). The header and the footer never scroll: only the body does, and only vertically. The modal itself never scrolls.
- While the body has more content above or below, a hairline and a soft shadow mark that edge. This is CSS alone (local and scroll backgrounds, which every webview Quayside runs in draws), with no scroll listener.
- Nothing scrolls sideways. Long ids, digests and paths wrap (`overflow-wrap: anywhere`), or show a short form with the whole value in a tooltip and in the accessible name. A code block, diff or log inside a body scrolls sideways on its own; the body never does.
- A body that scrolls and holds no control is focusable and named after the dialog, so the keyboard can scroll it (axe's `scrollable-region-focusable`).
- `ConfirmDialog` and `FormDialog` get the structure from `ui.tsx`. Dialogs that build their own `ModalOverlay` use the same classes, or a shared frame component, so no dialog keeps a layout of its own.
- While a dialog is open, toasts stack from the window's top corner, so a toast never covers its footer. Toasts sit above dialogs, and with wide and full dialogs reaching the bottom right corner, a toast at the bottom covered their primary button.

## Bulk confirmations

- `ConfirmOptions` takes `items`: what the action affects, one row each, in a list under one sentence that says what happens ("All data in these volumes is deleted. This can't be undone.").
- A row holds the name in mono, as its short form where one exists (a 12-character id) with the full name in a tooltip, and a quiet detail where it matters (the driver, the size).
- An item the action will skip says so in its own row ("In use by shop-api-1, so it stays"), instead of a sentence about all of them. An item it takes at a cost beyond itself says that in its row in warn ink: a part of Quayside's Kubernetes cluster reads "Quayside's Kubernetes cluster can't start without it".
- The list shows every item. With many, the body scrolls between the header and the buttons. The title keeps the count.
- Every bulk action from the selection bar uses it: Containers, Images, Volumes, Networks and any other.

## Checks and docs

- DOM tests: a confirmation with 200 items keeps its title and its buttons inside the modal's box while the body scrolls; no dialog's content is wider than its modal; rows show their details, and skipped items say why.
- A flow, `e2e/flows/dialogs.mjs`:
  - select 8 volumes with 64-character names and press Delete…, at 960x640 and at 1920x1080;
  - open the Run dialog at 960x640, add ports, variables and mounts until it overflows, scroll it, and reach Run from the keyboard.

  Its audit routes cover the tall dialog and the bulk confirmation in every mode, including the pseudo-locale.
- Every flow that opens a dialog keeps passing. No dialog the audit opens scrolls sideways: `spill` catches content past the modal, and a check confirms each `.modal`'s scroll width equals its client width.
- Performance: opening a dialog stays within the render budget in [docs/testing.md](../testing.md); a 500-item confirmation renders in one frame on the bench machine; nothing listens to scroll.
- `DESIGN.md` gets a Dialogs section: the sizes, the structure, and the bulk confirmation.
- Docs pages that show a dialog keep current screenshots, and `website/shots/dialogs.json` adds the bulk confirmation in light and dark at both window sizes.
- One CHANGELOG entry under `## [Unreleased]`.
