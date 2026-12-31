---
section: Dockerfile editor
---

- The Dockerfile workbench is an editor now. It colors Dockerfile syntax, folds each stage, heredoc and long instruction, and has search and replace, multiple cursors, go to line, comments with Ctrl+/ and Format with Shift+Alt+F. Resting the pointer on an instruction, or Ctrl+Shift+Space, shows what it does and what catches people out.
- Quayside checks the editor's text as you type. Each problem and warning is underlined, with its lamp's shape in the gutter, and its card offers Fix, Explain and, for Docker's own build checks, Skip This Check. Fixes change the editor's text, so Ctrl+Z takes them back. F8 and Shift+F8 move between problems and tell a screen reader which one it is.
- Ctrl+S saves the Dockerfile with its own line endings. When the file changed on disk since the editor read it, Save asks first, with Compare, Reload From Disk and Overwrite, and coming back to Quayside offers Reload. Build… saves before it opens the build dialog.
- Unsaved text and its undo history wait while you use the rest of Quayside, Recent Dockerfiles marks those files Unsaved, and Quayside asks first when closing its window would lose them.
