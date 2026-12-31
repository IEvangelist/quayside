---
section: Dockerfile editor
---

- The Dockerfile workbench is an editor now. It colors Dockerfile syntax, folds each stage, heredoc and long instruction, and has search and replace, multiple cursors, go to line, comments with Ctrl+/ and Format with Shift+Alt+F. Resting the pointer on an instruction, or Ctrl+Shift+Space, shows what it does and what catches people out.
- Quayside checks the editor's text as you type. A problem or warning underlines its instruction's keyword, every finding puts its lamp in the gutter, and its card offers Fix, Explain and, for Docker's own build checks, Skip This Check. A fix changes the editor's text, and Undo in the status row, or Ctrl+Z in the editor or the panel, takes it back. F8 and Shift+F8 move between problems and tell a screen reader which one it is.
- Ctrl+S saves the Dockerfile with its own line endings. When the file changed on disk since the editor read it, Save asks first, with Compare, Reload From Disk and Overwrite, and coming back to Quayside offers Reload. Build… saves before it opens the build dialog.
- The Findings, Optimize, Security, Validate and Learn tabs sit in a panel under the editor, one line a finding. Drag the bar between them or use its arrow keys, maximize the panel with a click, and fold it to its tabs with Ctrl+Shift+M. Quayside remembers its height and whether it was folded.
- Unsaved text and its undo history wait while you use the rest of Quayside, Recent Dockerfiles marks those files Unsaved, and Quayside asks first when closing its window would lose them.
