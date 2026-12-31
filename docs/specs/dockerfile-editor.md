# Write Dockerfiles in Quayside

Backlog id `dockerfile-editor`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None. The editor is parity with an IDE and ships on. Suggestions from registries are a setting, on by default. |
| Depends on | The Dockerfile workbench (`src/pages/DockerfileWorkbench.tsx`), its checks (`src-tauri/src/craft`), Explore's registry search and tags (`src-tauri/src/hub.rs`), registry sign-in, the security scanners |
| Touches | See "Who owns what" below. Four sessions build it in parallel. |

Why: the maintainer asked for it, verbatim: "For the building experience, I would like to have the ability for like a plus sign to create a new Docker file, and then I would like syntax highlighting and statement completion and the statement completion could be tied into the authenticated registries or any of them that are available for free uh, but I would like statement completion and a full kind of editor experience for Docker files when we're building those out then I would like like uh a validation step and optimization and recommendations and all of that stuff that we've already kind of have built around that maybe security as well, but please plan on building that out too."

Today the workbench shows a Dockerfile read-only with Quayside's checks on its lines, and Open in VS Code is the way to change it. Docker Desktop has no Dockerfile editor either; Docker's own completion lives in the VS Code extension (Docker DX), which doesn't know which registries you signed in to or what's on your engine. Quayside knows both.

## What people get

- A **+** on the Builds page (and **New Dockerfile…** in the command palette and the Recent Dockerfiles card) that creates a Dockerfile in a folder you choose, from a starter that matches the project in that folder, a language starter, or an empty file, and opens it in the editor.
- The workbench's source becomes an editor: Dockerfile highlighting (directives, instructions, flags, variables, heredocs, JSON exec form, image references), line numbers, folding by stage, search and replace, multiple cursors, undo, comment toggling, Format Document, and hover help for every instruction.
- Completion for instructions and their flags, `--mount` keys and values, parser directives, build check names, stage names, ARG and ENV variables (and BuildKit's predefined ARGs), files in the build folder for COPY and ADD, and base images and tags: from the engine's own images, a built-in list of official images, Docker Hub, Quay and Microsoft Artifact Registry, GitHub Container Registry, and every registry you signed in to. Tags list newest first with their size and platforms; `@` offers the tag's digest.
- Quayside's checks run as you type, on the text in the editor, with fixes that change the editor's text (undoable) rather than the file.
- Optimize, Security and Validate panels under the editor: cache and size advice with smaller base images and the last build's step times on the lines that took them; security findings, the base image's vulnerabilities from Trivy or Grype, end-of-life base images and Pin to Digest; and BuildKit's own checks (`docker build --check`) on the text in the editor.
- Save (Ctrl+S) with a check that the file didn't change on disk meanwhile, and Build… that saves first.

## Who owns what

| Session | Builds | Owns |
|---|---|---|
| `df-editor` | The editor, checks as you type, fixes in the editor, save, the workbench page | `src/components/dockerfileEditor/` (new), `src/pages/DockerfileWorkbench.tsx`, `src/lib/dockerfileEditor.ts` (new), `src/lib/dockerfileEditorCalls.ts` (new, kept out of startup), `src-tauri/src/craft/editor.rs` (new), the editor's CSS, `demo/fixtures/features/dockerfile-editor.ts`, `e2e/flows/dockerfile-editor.mjs`, `website/shots/dockerfile-editor.json`, `DESIGN.md` |
| `df-completion` | Completion and image hovers, the registry suggestions setting | `src/lib/dockerfileCompletion.ts` and `src/lib/dockerfileCompletion/`, `src/lib/imageSuggest.ts` (new), `src-tauri/src/craft/complete.rs` (new), `src/settings/sections/builds.tsx` (new), `demo/fixtures/features/dockerfile-completion.ts`, `e2e/flows/dockerfile-completion.mjs`, `website/shots/dockerfile-completion.json`, the privacy page |
| `df-insights` | New checks, Optimize, Security and Validate panels, build times on lines | `src/components/DockerfileInsights.tsx`, `src/lib/dockerfileInsights.ts`, `src-tauri/src/craft/validate.rs` (new), `src-tauri/src/craft/rules.rs`, `src-tauri/src/craft/eol.rs` (new), `src/lib/dockerfileDocs.ts`, `demo/fixtures/features/dockerfile-insights.ts`, `e2e/flows/dockerfile-insights.mjs`, `website/shots/dockerfile-insights.json`, the checks table in `website/content/docs/builds.md` |
| `df-new` | The **+**, the New Dockerfile dialog and its starters | `src/components/NewDockerfileDialog.tsx` (new), `src/lib/dockerfileStarters.ts` (new), `src-tauri/src/craft/starters.rs` (new) and `src-tauri/src/craft/starters/`, the header and Recent Dockerfiles card in `src/pages/Builds.tsx`, the palette command, `demo/fixtures/features/dockerfile-new.ts`, `e2e/flows/dockerfile-new.mjs`, `website/shots/dockerfile-new.json` |

Shared, with one section each: `website/content/docs/dockerfile-editor.md` (each session writes the sections marked with its id), `src-tauri/src/lib.rs` (each adds its commands after its marker comment), `src/locales/` (run `node scripts/i18n.mjs extract`; the coordinator translates), `changes/` (one fragment per session), `website/src/app-links.mjs`.

## Contracts

These exist as stubs on the base branch so each session builds against them. Change a contract only by messaging the coordinator, who tells the others.

`src/lib/dockerfileCompletion.ts` (df-completion fills it in; df-editor adds it to the editor):

```ts
export interface CompletionDeps {
  /** The engine whose images and sign-ins completion reads. */
  engine: () => EngineKind | null;
  /** The build folder, for COPY and ADD sources. Null for none. */
  context: () => string | null;
}
/** Everything completion adds to the editor: autocompletion with its keymap, and hovers on images. */
export function dockerfileCompletion(deps: CompletionDeps): Extension;
```

df-editor never adds `autocompletion()` itself; this extension carries it, so there's one completion configuration.

`src/components/DockerfileInsights.tsx` (df-insights fills it in; df-editor shows the panels as tabs):

```ts
export interface InsightProps {
  /** The latest check of the editor's text. */
  check: DockerfileCheck;
  /** The editor's text now. */
  text: string;
  engine: EngineKind | null;
  /** Moves the editor's cursor to a line and focuses the editor. */
  onJump: (line: number) => void;
  /** Applies fixes (finding ids or `base:` ids) to the editor's text. */
  onFix: (fixes: string[]) => void;
}
export function OptimizePanel(props: InsightProps): ReactNode;
export function SecurityPanel(props: InsightProps): ReactNode;
export function ValidatePanel(props: InsightProps): ReactNode;
/** The counts the tabs show. */
export function insightCounts(check: DockerfileCheck): { optimize: number; security: number };
```

`src/lib/dockerfileInsights.ts`:

```ts
export interface LineNote {
  line: number;
  /** A few words at the end of the line: "12.4 s", "cached". */
  text: string;
  tone: "neutral" | "good" | "warn";
  /** The longer form, for the tooltip and screen readers. */
  title: string;
}
/** Notes for the lines of a Dockerfile, from its last build. Empty while there's none. */
export function useLineNotes(path: string | null, text: string): LineNote[];
```

df-editor's editor takes `lineNotes: LineNote[]` and shows them after the line's text, muted, with the title as the tooltip and accessible name.

`src/lib/dockerfileEditor.ts` (df-editor fills it in; df-new's Recent Dockerfiles card reads it):

```ts
/** Paths of Dockerfiles with unsaved changes in the editor. */
export function useUnsavedDockerfiles(): ReadonlySet<string>;
```

## The editor (`df-editor`)

### Engine

CodeMirror 6 (`@codemirror/view`, `state`, `language`, `commands`, `search`, `lint`, `autocomplete`, `@lezer/highlight`), loaded only with the workbench's lazy chunk. Monaco was the other candidate: it's several megabytes, ships its own accessibility model and theming, and wants web workers. CodeMirror's packages total about a tenth of that, render a real `contenteditable` that screen readers read, and theme through CSS variables, so light, dark, forced colors and the text size setting follow the app without code.

### Language

A `StreamLanguage` for Dockerfiles in `src/components/dockerfileEditor/language.ts`, matching the Rust parser (`craft/dockerfile.rs`): parser directives (`# syntax=`, `# escape=` and its effect on continuations, `# check=`) only before the first instruction, comments, instruction keywords in any case, flags and their values, `AS name`, image references on FROM (name, tag and digest as separate tokens), variables (`$NAME`, `${NAME:-default}`), strings, JSON exec form, line continuations, and heredocs (`<<EOF`, `<<-EOF`, quoted delimiters) with their bodies. Folding: each stage from its FROM to the line before the next FROM, and each heredoc. The colors come from DESIGN.md's tokens and the theme of the code views Shiki already colors, so a Dockerfile looks the same in the editor and in a build's Dockerfile tab.

### Checks as you type

- `craft_dockerfile_check_text(text, path, context)` in `craft/editor.rs` runs the same parser and rules on the editor's text and returns a `Check`, as `craft_dockerfile_check` does. `text` is capped at 1 MiB, as files are, and the path must pass the same test as Save's (below), so the editor can't be pointed at a file that isn't a Dockerfile.
- The build folder's facts (`context::gather`, which walks up to a few thousand files) are cached per folder and Dockerfile for 15 seconds, and saving or applying a fix drops the entry, so typing never walks the folder again. A check of the file (`craft_dockerfile_check`, which runs when the window comes back) walks it and refreshes the entry. A unit test counts the walks.
- The editor checks 300 ms after the last change, keeps one check in flight, and drops a result for text that has changed since.
- Findings become CodeMirror diagnostics: problem is an error, warning a warning, note an info. Each one's range is the first word of the finding's first line, the instruction's keyword, so a continued `RUN` isn't underlined across its lines: wavy for a problem, dotted for a warning, nothing for a note, and the lamp's icon in the gutter. Each card has Fix (when fixable), Explain (selects it in the Findings tab) and, for findings that mirror a BuildKit check, Skip This Check (adds the check to the file's `# check=skip=` directive). They're the editor's own buttons inside the message rather than CodeMirror's actions, whose accessible names CodeMirror writes in English, and each is named with its finding's title ("Fix: WORKDIR is a relative path").
- F8 and Shift+F8 move the cursor between problems, announce each one ("Warning on line 3, 2 of 11: …") and open a card listing every finding on that line (a `StateField` shown with `showTooltip`). Ctrl+. moves focus to the card's buttons, Tab stays among them, and Escape or focus leaving the card closes it. The status row under the editor counts what the check found, problems, warnings and notes; the header doesn't repeat it.

### Fixes in the editor

`craft_dockerfile_fix_text(text, path, context, fixes, write_ignore)` runs `plan()` on the given text instead of reading the file, and returns `{ text, files, applied, skipped, wroteIgnore }`: the new text, each file's diff (the Dockerfile, and a new `.dockerignore` when a fix makes one), what applied and what was skipped. `plan()` takes a `FixSource` (the text, and the file's fingerprint when it came from disk) so it, the review's preview and `fix_text` share one path. The editor applies the new text as one transaction, so one undo takes it back. One fix that changes only the Dockerfile applies straight away; several fixes, or one that makes a `.dockerignore`, open the review dialog with the diffs, and confirming it calls `fix_text` again with `write_ignore`, which writes the `.dockerignore` then. The Dockerfile itself is only written by Save. A fix made straight away shows "Fixed" with Undo in the status row until six seconds pass or the text changes. Ctrl+Z and Ctrl+Y anywhere on the page but a field, the editor or a dialog go to the editor's history, so a fix chosen in the panel can be taken back without moving focus.

### Save

- `craft_dockerfile_save(path, context, text, expected, overwrite)` writes atomically and returns `{ kind: "saved", check }` with the new `Check`, or `{ kind: "conflict", text, fingerprint }` when the file's fingerprint isn't `expected` and `overwrite` is false (`text` is null when the file is gone). A conflict is a result rather than an error, so the UI needn't parse error text. It refuses a path that isn't absolute, a parent folder that doesn't exist, text over 1 MiB, a file on disk that isn't UTF-8, and a file that isn't named like a Dockerfile (`Dockerfile`, `Containerfile`, `*.Dockerfile`, `*.dockerfile`, `Dockerfile.*`, `Containerfile.*`, never `*.dockerignore`) unless the file there already parses as one. Through a symbolic link, it writes the file the link leads to.
- On a conflict the editor offers Compare (the diff between the file and the editor), Overwrite and Reload From Disk.
- The file keeps its line endings, byte order mark and final newline: the editor reads them from the loaded text and writes them back, adding the final line break again when the file had one and the text lost it.
- Unsaved text survives leaving the page for the rest of the session (kept in memory, at most 20 files, saved ones dropped first), and Recent Dockerfiles marks those files Unsaved. Leaving the workbench with unsaved changes doesn't ask; closing the window does, when any Dockerfile is unsaved. The guard listens for the close only while something is unsaved. When the window closes to the tray, it doesn't ask, since the window and its text stay. Quit from the tray doesn't ask either.
- When the window regains focus, the editor compares the file's fingerprint with what it loaded and offers Reload when it changed and the editor has no unsaved changes of its own.
- Build… saves first when the text is unsaved, then opens the build dialog as today.

### Everything else an editor has

Search and replace (Ctrl+F, Ctrl+H), go to line (Ctrl+G), toggle comment (Ctrl+/), Format Document (Shift+Alt+F: keyword casing, trailing spaces, a final newline, and continuation lines indented the same), select next occurrence (Ctrl+D), multiple cursors, bracket matching, and the active line. Every phrase CodeMirror shows goes through `t()` with `EditorState.phrases`. Hover on an instruction keyword, or Ctrl+Shift+Space with the cursor on it, shows its entry from `src/lib/dockerfileDocs.ts` with a link to Docker's reference. Mac shortcuts use Cmd, apart from go to line (Ctrl+G), find and replace (Cmd+Alt+F) and folding (Cmd+Alt+[ and ]).

### Accessibility

- The editor's content is labeled with the file's name and described by the status row. Problem counts are announced politely after a check, never on each keystroke.
- Tab inserts indentation, and Escape then Tab leaves the editor, using CodeMirror's tab focus mode (Ctrl+M toggles it, Shift+Alt+M on macOS). The keyboard shortcuts dialog lists both.
- The content is the tab stop (`tabindex="0"`), so an editor whose lines are wider than it, which scrolls, passes axe's scrollable-region-focusable.
- Every token keeps 4.5:1 on the editor's surface and the active line (a translucent tint). Text in the selection, search matches, bracket and selection matches and the problem under the cursor takes the text color, so it keeps 4.5:1 on their fills too; the current search match keeps the selection's fill and adds a ring rather than stacking a second fill.
- Cards live in the document's body, so they follow the editor when something above it (the stages strip, a banner) appears or changes size: the editor watches what comes before it and calls `repositionTooltips`.
- Selection, cursor, diagnostics and folded lines stay visible in forced colors and in every audit mode.
- At every size the editor keeps at least 12 lines. At 960x640 the panel under it starts folded to its tabs.

### The workbench page

The editor replaces `DockerfileCode`. The side tabs become Findings, Optimize, Security, Validate and Learn: Base Image moves into Optimize, and `?tab=base` opens Optimize. The tabs are text only, as the app's other tab rows are, with counts in parentheses. The header keeps Copy Path, Show in Folder, Open in VS Code and Build…, and gains Save; the check's result is in the status row under the code, so the header names the file and its path. The stages strip stays above the editor; selecting a stage folds the others.

The tabs sit in a panel under the editor, as an IDE's bottom panel does, since findings read as a list and the code wants the width. Between them is a window splitter (`PanelSplitter.tsx`, `role="separator"`, its value the panel's share of the height): drag it, or use the arrows (24px), Page Up and Down (96px), Home (tallest) and End (shortest), and Enter folds the panel. Maximize the Panel and Restore the Panel do by click what dragging does (WCAG 2.5.7). Hide the Panel, Enter on the splitter and Ctrl+Shift+M (VS Code's Problems key, and free in the editor's keymap and the app's) fold it to its tabs; a tab, Show the Panel or Ctrl+Shift+M opens it. Folding moves focus from inside the panel to the code, and from the splitter to Show the Panel. The panel opens at 38% of the room the window leaves, between its tabs plus 8rem and what leaves the editor 12 lines, or with all the room a shorter file's lines leave; that's decided when the file opens, so typing never moves the bar. When the panel and 12 lines don't fit, as at 960x640, it starts folded, and opening it or linking to a tab scrolls it into view. Its height and state are kept in `localStorage` (`quayside.dockerfileEditor.panel.v1`, `{ open, height? }` with a height only once someone sets one, fixture in `src/test/fixtures/v0.14.1/`), shared by every Dockerfile.

The panel's contents are laid out for a wide, short area. Findings is a grid list, one row a finding (the severity's icon, named for screen readers, then line, title, category and a wand for Fix), with the chosen finding explained beside the list once the panel is 52rem wide, and under it below that; the explanation's buttons stay pinned to its foot. Review N Fixes… for the open tab sits at the end of the tab row. Optimize and Security list their findings as rows that open in place, and put the last build and the base image in a column beside them; Validate's warnings are rows too, BuildKit's message first and the rule after it.

## Completion (`df-completion`)

### What completes

| Where | Offers |
|---|---|
| Start of a line | Instructions, with their summary from `dockerfileDocs.ts`, and snippets: a multi-stage build when the file is empty, `RUN` with a cache mount for the package manager the file uses, a non-root `USER` for the base image, `HEALTHCHECK`, exec-form `CMD` and `ENTRYPOINT` |
| First lines, after `#` | `syntax=docker/dockerfile:1`, `escape=`, `check=skip=` and `check=error=true`, and BuildKit's check names after `skip=` |
| After `--` | The instruction's flags: FROM `--platform`; COPY `--from`, `--chown`, `--chmod`, `--link`, `--parents`, `--exclude`; ADD `--checksum`, `--keep-git-dir`, `--chown`, `--chmod`, `--link` and `--exclude` (ADD takes neither `--from` nor `--parents`); RUN `--mount`, `--network`, `--security`; HEALTHCHECK's timings. Each once, except `--mount` and `--exclude` |
| Flag values | `--platform=` platforms, with `$BUILDPLATFORM` and `$TARGETPLATFORM`; `--from=` stages and images; `--mount=` keys (`type`, `target`, `source`, `from`, `id`, `sharing`, `mode`, `uid`, `gid`, `required`) and their values; `--network=` and `--security=` values |
| `$` and `${` | ARG and ENV names in scope at that line, then BuildKit's predefined ARGs (`TARGETPLATFORM`, `TARGETOS`, `TARGETARCH`, `TARGETVARIANT`, `BUILDPLATFORM`, `BUILDOS`, `BUILDARCH`, `BUILDVARIANT`, the proxy ARGs) |
| FROM and `--from=` | Stage names defined above, then images (below) |
| After `image:` | Tags for that repository |
| After `image@` | The digest of the tag typed before it, or of `latest` |
| COPY and ADD sources | Files and folders in the build folder, one level at a time, marking what `.dockerignore` leaves out |
| EXPOSE, USER, SHELL, STOPSIGNAL | `/tcp` and `/udp`; the base image's usual non-root user (`node`, `nonroot`, `app`, `65532`); `["/bin/sh", "-c"]` and PowerShell's for Windows bases; signal names |

### Images

Image suggestions merge these sources, labeled, and ranked by how well the name matches, then local, official and signed in before the rest:

1. The engine's images, from the images list the app already holds (`[engine, "images"]`), read once if it isn't loaded.
2. A built-in list of official and widely used bases (Docker Hub's official images, `mcr.microsoft.com/dotnet/*`, `gcr.io/distroless/*`, `cgr.dev/chainguard/*`, `eclipse-temurin`, `scratch`), with a line each, so completion works offline.
3. Docker Hub search (`image_search` with `hub`) for names without a registry; MCR or Quay search when the name starts with `mcr.microsoft.com/` or `quay.io/`.
4. GitHub Container Registry packages (`ghcr_browse`) when the name starts with `ghcr.io/<owner>/`.
5. Every registry signed in to on the engine (`registries_list`): its repositories (`registry_catalog`) when the name starts with its host, and its host as a suggestion when the name could start one.

Tags come from `image_tags`, which already reads Docker Hub, Quay, MCR and any registry with the engine's credentials. The engine's own tags of the image come first, then the registry's: tags for this computer's platform before the rest, then plain tags, then each variant group (`-alpine`, `-slim`) together, the most recently pushed group first; within a group the floating tags (`latest`, `lts`, `alpine`) newest first, then version tags sorted as versions, newest first. Each shows when it was pushed and its size, with its platforms in the panel beside the list. Digests come from `registry_tag_details`: the tag's index digest, and its platform digest as a second choice.

Two sources feed CodeMirror: a synchronous one for everything local (`dockerfileCompletion/local.ts`) and an asynchronous one for registries (`dockerfileCompletion/registry.ts`), which leaves out every name the local one can show, so an image is listed once. Within a match, `boost` sets the order above (stages, local, official and signed in, the rest) and `sortText` keeps each source's own ranking among equal ones.

### Cost and privacy

- Completion's code and CodeMirror's autocomplete, about 87 KB minified, load in a chunk of their own, so the workbench's chunk with CodeMirror stays under 450 KB and the editor shows the file without waiting for them. `dockerfileCompletion` starts the load the first time it's called and returns a stand-in until then, which turns completion on in the same editor when the chunk arrives.
- Built-in sources answer synchronously; network sources wait 150 ms after the last keystroke, are cancelled by the next one, run one at a time per source, and are cached for 10 minutes by source and text. A result is capped at 50 items, after it's filtered by what's typed, so a capped list never hides a match.
- What reaches a registry is the image name being typed, sent only to that registry (Docker Hub for names without one). Credentials stay in the backend, as they do for Explore.
- **Settings** > **Builds** (`src/settings/sections/builds.tsx`, in the Images and storage group) gets "Suggest images from registries while you type", on by default. It's the `imageSuggestions` preference, so a policy can set or lock it, and the extension reads it with `preferenceNow` because it runs outside React. Off, completion uses the engine's images, the built-in list and stage names. The privacy page says what's sent and where.
- A registry that can't be reached, or refuses, adds nothing and says so once in the completion list's footer, never in a toast. Quayside doesn't ask that registry again for a minute, so typing offline doesn't queue a request per pause.
- Completion reads the images and sign-ins the app already holds (`[engine, "images"]`, `[engine, "registries"]`) through the app's one `QueryClient` (`src/lib/queryClient.ts`), reading each once when the app hasn't.

### Hovers

Hovering an image on a FROM line shows its size, platforms and when the tag was pushed, from the same cache, and the latest scan's counts when Quayside scanned it. Hovering a variable shows where it's declared and its default.

### The context paths command

`craft_context_paths(context, dir)` lists one folder level inside the build folder: `{ entries: [{ name, dir, ignored }], truncated }`, where `ignored` says the build folder's `.dockerignore` excludes the entry (completion knows the build folder, not the Dockerfile, so a Dockerfile's own `<name>.dockerignore` isn't read). `dir` is relative; `..`, absolute paths and links that lead outside the build folder are refused (canonicalize, then check the prefix), and a link inside a listing that leads outside is left out. A folder that doesn't exist yet, as while its name is typed, lists nothing. At most 500 entries, folders first. The editor keeps a listing for 5 seconds, so typing within one folder asks once.

## Validate, optimize, secure (`df-insights`)

### New checks in `craft/rules.rs`

| Rule | Category | Finds |
|---|---|---|
| `secret-in-source` | security | Credentials written into the file: AWS access key IDs, GitHub, GitLab, Slack and npm tokens, private key blocks, passwords in URLs (`https://user:pass@`), and `--password` or `-p` with a value for login commands. The finding masks the value. |
| `insecure-download` | security | `curl -k` or `--insecure`, `wget --no-check-certificate`, `pip --trusted-host`, `npm config set strict-ssl false`, `git -c http.sslVerify=false`, the same through `NODE_TLS_REJECT_UNAUTHORIZED`, `PYTHONHTTPSVERIFY`, `NPM_CONFIG_STRICT_SSL` and `GIT_SSL_NO_VERIFY`, and downloads over `http://` piped or saved and run. Fixable when the line has one `-k`, `--insecure` or `--no-check-certificate` to remove. |
| `insecure-build` | security | `RUN --security=insecure`, and `--network=host` as a note |
| `key-in-image` | security | COPY or ADD of `id_rsa`, `id_ed25519`, `.ssh/`, `*.pem`, `*.key`, `.npmrc`, `.pypirc` or `.env` (not `.env.example` and its kin, nor certificates and public keys) |
| `base-end-of-life` | security | A base whose version is past its end of life: Node.js, Python, Go, .NET, Java (Temurin and OpenJDK), PHP, Ruby, Debian, Ubuntu and Alpine, from a table in `craft/eol.rs` with the date it was taken from endoflife.date (2026-12-31). Fixable: the newest supported version of the same variant (`node:16-alpine` to `node:26-alpine`), with distribution codenames dropped and no fix for variants it doesn't know. Debian counts by its LTS end, and a Debian release in LTS only is a note naming the current release; Ubuntu counts by standard support. `craft_base_lifecycle(image)` gives the panel each part's dates. |

Each gets unit tests that hit and miss, an entry in the checks table on the Builds docs page, and Learn text where it teaches something. MCP's `check_dockerfile` returns them without changes.

### Validate with BuildKit

`craft_dockerfile_validate(engine, text, path, context, jobId)` in `craft/validate.rs` runs BuildKit's checks on the editor's text: `docker buildx build --call=check,format=json --progress=plain --file - -- <context>` with the text on stdin (`-` as the context when the engine can't read this computer's folders, as over SSH), as an Activity job with Cancel and a 2-minute timeout. It returns each warning with its rule, description, URL and lines, or the parse error with its line; a Buildx without `--call` is `unsupported` with "needs Buildx 0.15 or later". The captured outputs it's tested on are in `src-tauri/tests/fixtures/buildkit-check/`. Engines that can't run it (Podman, Apple containers, WSL Containers today, Docker's Windows engine) say why through `capabilities()` (`builds.check`) and `supportOf`, and the panel shows the reason. A live test on every engine checks one Dockerfile with a known warning on Docker and the refusal elsewhere. The Validate panel runs it on demand, keeps the last result per file while Quayside runs, says when the text has changed since, lists results with Jump, and marks the BuildKit checks Quayside's agree with.

### Optimize

Cache and size findings with Fix, and Review N Fixes… (at the end of the tab row) for the fixable ones together, which opens the review dialog through `onFix`; the last build of this Dockerfile, from the build history: its slowest steps with their times, how many came from cache, and Jump; and the base image advice that was the Base Image tab. `useLineNotes` maps that build's steps to lines by their instruction text, stage by stage, and the editor shows the times at the end of those lines. It reads the history once when the editor opens (`builds_list`, no polling) and again when a build starts or finishes.

### Security

Security findings first, with Review N Fixes… as on Optimize; then the final stage's base image: its end-of-life status for each part (the runtime, and the distribution under it), whether it's pinned (Pin to Digest looks up the digest with `registry_tag_details` and applies a `base:` fix), and its vulnerabilities. With Trivy or Grype installed, the panel shows the latest scan of that image (`security_report`) or offers Scan, which pulls the image if the engine doesn't have it and runs the existing scan job; without a scanner it offers the existing install.

## New Dockerfile (`df-new`)

- The **+** sits in the Builds page header as an icon button named New Dockerfile, with a tooltip, before Containerize a Folder…. Recent Dockerfiles gets New Dockerfile… in its header while it lists files, and in its empty state when it doesn't; the palette's New Dockerfile… opens `/builds?new=1` (`&folder=` names the folder). Recent Dockerfiles marks files `useUnsavedDockerfiles()` names with an Unsaved tag.
- The dialog asks for a folder (a typed full path, Choose Folder…, or Recent folders: the last folder used, kept as `quayside.newDockerfile.v1`, and the folders of recent Dockerfiles), a file name (`Dockerfile`, or `Dockerfile.<starter>` such as `Dockerfile.node` when the folder has one, numbered past any taken), and a starter. With a folder chosen, Quayside reads it as Containerize does and puts the starter for the project it finds first, labeled with what it found and the files that said so; a folder with projects only in subfolders offers those. Below that: language starters (Node.js, Python, Go, .NET, Java, Rust, PHP, Ruby, a static site served by nginx), a multi-stage skeleton, and an empty file. Each starter shows a preview and its check result against the folder, with the starter's `.dockerignore` and the lines the folder's own files need added to it: every built-in starter passes Quayside's checks with no problems or warnings, and a test holds that on its own, in an empty folder and in one full of build output.
- The starters are cards of at least 11.5rem, so an image name wraps only after a `/` or a `:`, never at a hyphen inside a name or a tag. When the dialog's body scrolls under its footer, a scroll-driven mask fades its last 40px until the end is reached, as the tab rows fade a clipped edge, so a row the footer cuts off reads as more to scroll to.
- A name is a Dockerfile's (`Dockerfile`, `Containerfile`, `Dockerfile.*`, `Containerfile.*`, `*.Dockerfile`, `*.Containerfile`) in letters, numbers, dots, dashes and underscores, not a Windows device's (`NUL.Dockerfile`) and not an ending a system runs (`Dockerfile.bat`, `Dockerfile.sh`). `src-tauri/tests/fixtures/dockerfile-names/cases.json` holds the window and the backend to the same cases.
- Create writes the file with `craft_dockerfile_create(folder, name, text, dockerignore)`, which validates the name, writes atomically, writes the `.dockerignore` only when the folder has none and the box is ticked (taking the Dockerfile back out if that fails), and returns `{ kind: "created", check, wroteIgnore }`, or `{ kind: "exists", path }` without writing when something by that name is there; the dialog then offers Open It. The editor opens on the new file.
- `craft_dockerfile_starters(folder)` returns the starters, generated through the scaffold module (`walk`, `detect` and `generate`) for the detected project and for a typical project in each language, whose versions a test holds to the ones detection picks, and from files in `src-tauri/src/craft/starters/` for the rest. Containerize drafts Debian 13 images, and builds Go with the newest release (`generate::GO`), since go.mod's `go` line is a minimum.
- Reading a folder of 10,000 files for its starters takes under 300 ms in a release build (2 s in a debug one), held by `starters_read_a_10000_file_repository_within_the_budget`: the walk stops at Containerize's cap, only manifests are read, and the starters share one read of the folder. The dialog's code loads with its first opening, in a chunk of its own, so startup JavaScript doesn't grow.

## Tests

- Rust: text checks equal file checks for the same text; the context cache's walk count; `fix_text` equals `apply` for the same fixes; save's refusals (path, name, size, conflict) and line endings; context paths refuse escapes; every new rule hits and misses; the end-of-life table's dates parse and its fix names a supported version; validate parses BuildKit's JSON (a fixture captured from a real run) and its errors; every starter passes the checks; create refuses an existing file and bad names.
- Vitest: the stream language on every token kind, folding, Format Document; completion for each row of the table against an `EditorState`, ranking, cancellation and the cache; tag sorting; the buffer store; `useLineNotes`' mapping.
- DOM: the workbench edits, saves, shows a conflict, and fixes in the editor; the panels; the dialog.
- Flows: `dockerfile-editor` (edit, see a finding appear, fix it, save, conflict, build), `dockerfile-completion` (FROM with Hub, a signed-in registry and offline; tags; stages; variables; paths; setting off), `dockerfile-insights` (each panel; validate on Docker and unsupported on Podman; scan with and without a scanner), `dockerfile-new` (detected starter, language starter, existing file, cancel). Each covers its empty and error states, and `a11y:demo` runs the workbench and dialog routes in every mode.
- Live: validate on Docker; unsupported on Podman.

## Performance

| Budget | Measured by |
|---|---|
| Startup JavaScript doesn't grow; CodeMirror loads only with the workbench | `scripts/check-bundle.mjs`, before and after |
| The workbench's chunk with CodeMirror, which the editor waits for, stays under 450 KB minified; completion loads after it in a chunk of its own under 100 KB | `pnpm build` output, reported |
| `check_text` on the 1,000-line bench file: median under 5 ms, and no folder walk after the first | A bench next to `dockerfile/check_1000_lines`, and the walk count test |
| Local completion answers in under 5 ms median on the 1,000-line file | A Vitest perf test |
| A keystroke on line 900 of the 1,000-line file paints in under 50 ms, and the editor is ready under 500 ms after the check arrives | The `dockerfile-editor` flow, which reports both |
| No engine calls at rest on the workbench, visible or hidden | The polling budget test, with the route added |

## Docs

- A new page, `website/content/docs/dockerfile-editor.md`, under Builds in the nav (label "Editor"), with screenshots in light and dark: the editor with a finding and its fix, completion of images and of tags, each panel, the New Dockerfile dialog, and a conflict.
- The Builds page's "Check a Dockerfile" section links to it; its checks table gains the new rules.
- The privacy page: what completion sends, and where.
- Keyboard shortcuts on the shortcuts page and in the app's shortcuts dialog.
- `DESIGN.md`: the editor and its status row as a pattern.
- One changelog fragment per session in `changes/`.
