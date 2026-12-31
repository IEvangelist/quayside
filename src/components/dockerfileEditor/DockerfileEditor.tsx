import { defaultKeymap, history, historyField, historyKeymap, indentWithTab, isolateHistory, redo, undo } from "@codemirror/commands";
import { bracketMatching, foldEffect, foldGutter, foldKeymap, foldedRanges, indentUnit, unfoldEffect } from "@codemirror/language";
import { forEachDiagnostic, lintGutter, setDiagnostics, type Diagnostic } from "@codemirror/lint";
import { gotoLine, highlightSelectionMatches, openSearchPanel, search, searchKeymap } from "@codemirror/search";
import { Compartment, EditorState, StateEffect, StateField, type ChangeSpec, type Extension, type Text } from "@codemirror/state";
import {
  closeHoverTooltips,
  crosshairCursor,
  Decoration,
  drawSelection,
  dropCursor,
  EditorView,
  highlightActiveLine,
  highlightActiveLineGutter,
  highlightSpecialChars,
  hoverTooltip,
  keymap,
  lineNumbers,
  rectangularSelection,
  repositionTooltips,
  showTooltip,
  tooltips,
  WidgetType,
  type DecorationSet,
  type Tooltip,
} from "@codemirror/view";
import { openUrl } from "@tauri-apps/plugin-opener";
import { useEffect, useId, useImperativeHandle, useMemo, useRef, type ReactNode, type Ref } from "react";
import type { DockerfileFinding, FindingSeverity } from "../../lib/craft";
import { INSTRUCTIONS as DOCS } from "../../lib/dockerfileDocs";
import type { LineNote } from "../../lib/dockerfileInsights";
import { t, useT } from "../../lib/i18n";
import { dockerfile, structureOf } from "./language";
import { editorPhrases } from "./phrases";
import { formatDockerfile, skipCheck } from "./structure";

/** What the workbench asks of the editor. */
export interface DockerfileEditorHandle {
  /** Replaces the text as one change, which one undo takes back. */
  replace(text: string): void;
  /** Puts the cursor at a line's first word, scrolls it into view and focuses the editor. */
  jump(line: number): void;
  /** Puts the cursor at a line's first word and scrolls it into view, leaving focus where it is. */
  reveal(line: number): void;
  /** Folds every stage but the one whose FROM is on `line`; `null` unfolds them all. */
  showStage(line: number | null): void;
  /** Format Document. */
  format(): void;
  /** Adds a BuildKit check to the file's `# check=skip=` directive, as one change. */
  skip(check: string): void;
  focus(): void;
  /** Undo and Redo in the editor's history, for the page's own Ctrl+Z when focus is elsewhere. */
  undo(): void;
  redo(): void;
  /** The text now. */
  text(): string;
}

export interface DockerfileEditorProps {
  ref?: Ref<DockerfileEditorHandle>;
  /** The file's name, the editor's accessible name. */
  label: string;
  /** The text to start with, and the undo history kept from the last time the file was open. */
  initial: { text: string; snapshot?: unknown };
  /** A check's findings, and the text it checked: shown while the editor's text is still that text. */
  findings: readonly DockerfileFinding[] | null;
  checked: string | null;
  /** Notes at the ends of lines, such as how long each step took in the last build. */
  lineNotes: readonly LineNote[];
  /** Completion and hovers on images (`dockerfileCompletion`). */
  completion: Extension;
  /** What the status row says about the check. It describes the editor to screen readers. */
  status: ReactNode;
  /** More of the status row, before the cursor's place. */
  statusEnd?: ReactNode;
  onChange: (text: string) => void;
  /** Fix chosen on a finding in the editor. */
  onFix: (ids: string[]) => void;
  /** Explain chosen on a finding: shows it in the Findings tab. */
  onExplain: (id: string) => void;
  /** Something to say to screen readers, politely. */
  onAnnounce: (message: string) => void;
  /** The undo history and selection, kept when the editor goes, so they come back with the file. */
  onSnapshot?: (snapshot: unknown) => void;
}

const SEVERITY: Record<FindingSeverity, Diagnostic["severity"]> = { problem: "error", warning: "warning", note: "info" };

interface Handlers {
  fix: (ids: string[]) => void;
  explain: (id: string) => void;
  announce: (message: string) => void;
}

const findingOf = new WeakMap<Diagnostic, DockerfileFinding>();

/** When a pointer last went down anywhere, so focus that follows a click can tell it wasn't the keyboard's. */
let pointerAt = -Infinity;
let watchingPointer = false;
function watchPointer() {
  if (watchingPointer) return;
  watchingPointer = true;
  document.addEventListener("pointerdown", () => void (pointerAt = performance.now()), { capture: true, passive: true });
}

const severityName = (s: FindingSeverity) =>
  s === "problem" ? t("dockerfileChecks.severity.problem", "Problem") : s === "warning" ? t("dockerfileChecks.severity.warning", "Warning") : t("dockerfileChecks.severity.note", "Note");

function el<K extends keyof HTMLElementTagNameMap>(tag: K, className: string, text?: string) {
  const node = document.createElement(tag);
  node.className = className;
  if (text != null) node.textContent = text;
  return node;
}

/** Replaces the whole text with `next` as the smallest change, kept apart from typing in the undo history. */
function replaceAll(view: EditorView, next: string, userEvent: string) {
  const doc = view.state.doc.toString();
  if (doc === next) return false;
  let start = 0;
  while (start < doc.length && start < next.length && doc[start] === next[start]) start++;
  let endA = doc.length;
  let endB = next.length;
  while (endA > start && endB > start && doc[endA - 1] === next[endB - 1]) {
    endA--;
    endB--;
  }
  view.dispatch({ changes: { from: start, to: endA, insert: next.slice(start, endB) }, annotations: isolateHistory.of("full"), userEvent });
  return true;
}

/** Changes line by line, so the cursor stays where it was. */
function lineChanges(doc: Text, next: string): ChangeSpec[] {
  const lines = next.split("\n");
  const changes: ChangeSpec[] = [];
  for (let i = 1; i <= Math.min(doc.lines, lines.length); i++) {
    const line = doc.line(i);
    if (line.text !== lines[i - 1]) changes.push({ from: line.from, to: line.to, insert: lines[i - 1] });
  }
  if (lines.length > doc.lines) changes.push({ from: doc.length, insert: `\n${lines.slice(doc.lines).join("\n")}` });
  else if (lines.length < doc.lines) changes.push({ from: doc.line(lines.length).to, to: doc.length });
  return changes;
}

function formatDocument(view: EditorView, announce: (message: string) => void) {
  const doc = view.state.doc.toString();
  const next = formatDockerfile(doc);
  if (next === doc) {
    announce(t("dockerfileEditor.format.already", "The Dockerfile is already formatted."));
    return true;
  }
  view.dispatch({ changes: lineChanges(view.state.doc, next), annotations: isolateHistory.of("full"), userEvent: "format" });
  announce(t("dockerfileEditor.format.done", "Formatted the Dockerfile."));
  return true;
}

function skipInFile(view: EditorView, check: string, announce: (message: string) => void) {
  if (replaceAll(view, skipCheck(view.state.doc.toString(), check), "input.skipcheck"))
    announce(t("dockerfileEditor.skipCheck.done", "Added {{check}} to the checks this Dockerfile skips.", { check }));
}

/**
 * A finding as a diagnostic on its instruction's keyword, so the code under it stays readable: the
 * gutter marks the line, and the keyword carries the underline and opens the card. Its card has Fix,
 * Explain and Skip This Check as buttons of its own, named in the window's language.
 */
function toDiagnostics(doc: Text, findings: readonly DockerfileFinding[], handlers: Handlers): Diagnostic[] {
  return findings.map((f) => {
    const first = doc.line(Math.min(Math.max(f.line, 1), doc.lines));
    const indent = Math.min(/^\s*/.exec(first.text)![0].length, first.length);
    const keyword = /^\S+/.exec(first.text.slice(indent))?.[0].length ?? 0;
    const actions: { name: string; label: string; run: (view: EditorView) => void }[] = [];
    if (f.fixable) actions.push({ name: t("dockerfileEditor.action.fix", "Fix"), label: t("dockerfileEditor.findings.fixNamed", "Fix: {{title}}", { title: f.title }), run: () => handlers.fix([f.id]) });
    actions.push({
      name: t("dockerfileEditor.action.explain", "Explain"),
      label: t("dockerfileEditor.action.explainNamed", "Explain: {{title}}", { title: f.title }),
      // The explanation opens in the panel, so no card stays over the code.
      run: (view) => {
        view.dispatch({ effects: [setCard.of(null), closeHoverTooltips] });
        handlers.explain(f.id);
      },
    });
    const check = f.dockerCheck;
    if (check)
      actions.push({
        name: t("dockerfileEditor.action.skipCheck", "Skip This Check"),
        label: t("dockerfileEditor.action.skipCheckNamed", "Skip This Check: {{title}}", { title: f.title }),
        run: (view) => skipInFile(view, check, handlers.announce),
      });
    const diagnostic: Diagnostic = {
      from: first.from + indent,
      to: keyword ? first.from + indent + keyword : first.to,
      severity: SEVERITY[f.severity],
      message: f.title,
      source: check ? `${f.rule} · ${check}` : f.rule,
      renderMessage: (view) => {
        const box = el("div", "cm-df-diagnostic");
        const head = el("p", "cm-df-diagnostic-head");
        head.dataset.severity = f.severity;
        const lamp = el("span", "cm-df-severity");
        lamp.setAttribute("aria-hidden", "true");
        head.append(lamp, el("span", "", severityName(f.severity)));
        box.append(head, el("p", "cm-df-diagnostic-title", f.title), el("p", "cm-df-diagnostic-detail", f.detail));
        const row = el("div", "cm-df-diagnostic-actions");
        for (const action of actions) {
          const button = el("button", "cm-diagnosticAction");
          button.append(el("span", "btn-label", action.name));
          button.setAttribute("aria-label", action.label);
          button.type = "button";
          // The editor keeps focus, so the change lands where the cursor is, and an action taken from
          // the keyboard in the card F8 opened gives focus back to it.
          button.addEventListener("mousedown", (e) => e.preventDefault());
          button.addEventListener("click", () => {
            action.run(view);
            view.focus();
          });
          row.append(button);
        }
        box.append(row);
        return box;
      },
    };
    findingOf.set(diagnostic, f);
    return diagnostic;
  });
}

let lastProblem: { view: EditorView; index: number; pos: number } | null = null;

/**
 * The card F8 and Ctrl+. open on a line's findings, as resting the pointer opens it, so its Fix,
 * Explain and Skip This Check have a keyboard path. It closes when the text changes, the cursor
 * leaves the place it opened at, or Escape.
 */
const setCard = StateEffect.define<number | null>();
const cardField = StateField.define<number | null>({
  create: () => null,
  update(value, tr) {
    for (const e of tr.effects) if (e.is(setCard)) return e.value;
    if (value == null || tr.docChanged) return null;
    return tr.selection && tr.state.selection.main.head !== value ? null : value;
  },
  provide: (f) =>
    showTooltip.compute([f], (state) => {
      const pos = state.field(f);
      return pos == null ? null : { pos, above: false, create: (view) => ({ dom: cardDom(view, pos) }) };
    }),
});

/** The findings on the line at `pos`, each as its hover card shows it. */
function findingsOnLine(state: EditorState, pos: number) {
  const line = state.doc.lineAt(pos);
  const found: Diagnostic[] = [];
  forEachDiagnostic(state, (d, from, to) => void (from <= line.to && to >= line.from && found.push(d)));
  return found;
}

function cardDom(view: EditorView, pos: number): HTMLElement {
  const list = el("ul", "cm-tooltip-lint cm-df-card");
  list.setAttribute("aria-label", t("dockerfileEditor.card.label", "Findings on this line"));
  for (const d of findingsOnLine(view.state, pos)) {
    const item = el("li", `cm-diagnostic cm-diagnostic-${d.severity}`);
    item.append(d.renderMessage ? d.renderMessage(view) : el("span", "", d.message));
    if (d.source) item.append(el("div", "cm-diagnosticSource", d.source));
    list.append(item);
  }
  list.addEventListener("keydown", (e) => {
    // Tab and Shift+Tab go round the card's buttons rather than out to the window's chrome.
    if (e.key === "Tab") {
      const buttons = [...list.querySelectorAll<HTMLElement>("button")];
      const at = buttons.indexOf(document.activeElement as HTMLElement);
      if (at < 0 || buttons.length === 0) return;
      e.preventDefault();
      buttons[(at + (e.shiftKey ? buttons.length - 1 : 1)) % buttons.length].focus();
      return;
    }
    if (e.key !== "Escape") return; // i18n-ignore: a key name
    e.preventDefault();
    view.dispatch({ effects: setCard.of(null) });
    view.focus();
  });
  // Focus that leaves the card for anywhere but the editor closes it.
  list.addEventListener("focusout", (e) => {
    const to = e.relatedTarget as Node | null;
    if (to && (list.contains(to) || view.dom.contains(to))) return;
    if (view.state.field(cardField) != null) view.dispatch({ effects: setCard.of(null) });
  });
  return list;
}

/** Ctrl+.: the card for the cursor's line, with focus on its first action. */
function focusCard(view: EditorView) {
  const found = findingsOnLine(view.state, view.state.selection.main.head);
  if (found.length === 0) return false;
  const head = view.state.selection.main.head;
  if (view.state.field(cardField) !== head) view.dispatch({ effects: setCard.of(head) });
  requestAnimationFrame(() => document.querySelector<HTMLElement>(".cm-df-card .cm-diagnosticAction")?.focus());
  return true;
}

/** F8 and Shift+F8: the cursor to the next or previous problem, said aloud with its place in the list. */
function moveToProblem(view: EditorView, forward: boolean, announce: (message: string) => void) {
  const list: { from: number; to: number; diagnostic: Diagnostic }[] = [];
  forEachDiagnostic(view.state, (diagnostic, from, to) => list.push({ from, to, diagnostic }));
  if (list.length === 0) {
    announce(t("dockerfileEditor.problems.none", "No problems or warnings in this Dockerfile."));
    return true;
  }
  list.sort((a, b) => a.from - b.from || a.to - b.to);
  const head = view.state.selection.main.head;
  let index: number;
  if (lastProblem?.view === view && lastProblem.pos === head && lastProblem.index < list.length) index = (lastProblem.index + (forward ? 1 : list.length - 1)) % list.length;
  else if (forward) index = Math.max(0, list.findIndex((p) => p.from > head));
  else {
    const before = list.map((p) => p.from < head).lastIndexOf(true);
    index = before >= 0 ? before : list.length - 1;
  }
  const next = list[index];
  lastProblem = { view, index, pos: next.from };
  view.dispatch({ selection: { anchor: next.from }, effects: [EditorView.scrollIntoView(next.from, { y: "center" }), setCard.of(next.from)], userEvent: "select" });
  const finding = findingOf.get(next.diagnostic);
  const line = view.state.doc.lineAt(next.from).number;
  announce(
    t("dockerfileEditor.problems.at", "{{severity}} on line {{line}}, {{number}} of {{count}}: {{title}}", {
      severity: finding ? severityName(finding.severity) : next.diagnostic.severity,
      line,
      number: index + 1,
      count: list.length,
      title: next.diagnostic.message,
    }),
  );
  return true;
}

// ───────────── Instruction help ─────────────

/** What an instruction does, from dockerfileDocs.ts, with a link to Docker's reference. */
function helpDom(keyword: string): HTMLElement | null {
  const doc = DOCS[keyword];
  if (!doc) return null;
  const root = el("div", "cm-df-help");
  const title = el("p", "cm-df-help-title mono", keyword);
  title.translate = false;
  root.append(title, el("p", "cm-df-help-summary", doc.summary));
  if (doc.forms.length) {
    const forms = el("ul", "cm-df-help-forms mono");
    forms.translate = false;
    for (const f of doc.forms) forms.append(el("li", "", f));
    root.append(forms);
  }
  if (doc.gotchas.length) {
    const gotchas = el("ul", "cm-df-help-gotchas");
    for (const g of doc.gotchas) gotchas.append(el("li", "", g));
    root.append(gotchas);
  }
  const link = el("a", "link cm-df-help-link", t("dockerfileEditor.help.reference", "Docker's reference for {{keyword}}", { keyword }));
  link.href = `https://docs.docker.com/reference/dockerfile/#${keyword.toLowerCase()}`;
  link.addEventListener("click", (e) => {
    e.preventDefault();
    void openUrl(link.href).catch(() => undefined);
  });
  root.append(link);
  return root;
}

/** The instruction keywords on the first line of the instruction `line` is in: ONBUILD's trigger is one of its own. */
function keywordsAt(doc: Text, lineNumber: number): { keyword: string; from: number; to: number }[] {
  const ins = structureOf(doc).instructions.find((i) => i.line <= lineNumber && lineNumber <= i.argsEndLine);
  if (!ins) return [];
  const line = doc.line(ins.line);
  const m = /^(\s*)([A-Za-z]+)(\s+)?([A-Za-z]+)?/.exec(line.text);
  if (!m) return [];
  const from = line.from + m[1].length;
  const words = [{ keyword: m[2].toUpperCase(), from, to: from + m[2].length }];
  if (words[0].keyword === "ONBUILD" && m[3] && m[4]) {
    const at = from + m[2].length + m[3].length;
    words.push({ keyword: m[4].toUpperCase(), from: at, to: at + m[4].length });
  }
  return words;
}

const instructionHover = hoverTooltip((view, pos, side) => {
  const word = keywordsAt(view.state.doc, view.state.doc.lineAt(pos).number).find(
    (w) => pos >= w.from && pos <= w.to && !(pos === w.to && side > 0) && !(pos === w.from && side < 0),
  );
  // A keyword with a finding opens the finding's card instead; Ctrl+Shift+Space still shows the help.
  let found = false;
  if (word) forEachDiagnostic(view.state, (_d, from, to) => void (found ||= from < word.to && to > word.from));
  const dom = word && !found && helpDom(word.keyword);
  return word && dom ? { pos: word.from, end: word.to, above: true, create: () => ({ dom }) } : null;
});

const setHelp = StateEffect.define<Tooltip | null>();
const helpField = StateField.define<Tooltip | null>({
  create: () => null,
  update(value, tr) {
    for (const e of tr.effects) if (e.is(setHelp)) return e.value;
    return tr.docChanged || tr.selection ? null : value;
  },
  provide: (f) => showTooltip.from(f),
});

/** Shows what the instruction at the cursor does, and says its summary. */
function showHelp(view: EditorView, announce: (message: string) => void) {
  const head = view.state.selection.main.head;
  const words = keywordsAt(view.state.doc, view.state.doc.lineAt(head).number).filter((w) => DOCS[w.keyword]);
  const word = words.length > 1 && head >= words[1].from ? words[1] : words[0];
  const dom = word && helpDom(word.keyword);
  if (!word || !dom) {
    announce(t("dockerfileEditor.help.none", "The cursor isn't on an instruction."));
    return true;
  }
  view.dispatch({ effects: setHelp.of({ pos: word.from, above: true, create: () => ({ dom }) }) });
  announce(`${word.keyword}: ${DOCS[word.keyword].summary}`);
  return true;
}

// ───────────── Selected text ─────────────

const selectedMark = Decoration.mark({ class: "cm-df-selected" });

/**
 * Marks the selected text, so it takes the text color on the selection's fill (app.css): every
 * token keeps 4.5:1 there, and the selection can stay easy to see.
 */
const selectedText = EditorView.decorations.compute(["selection"], (state) =>
  Decoration.set(
    state.selection.ranges.filter((r) => !r.empty).map((r) => selectedMark.range(r.from, r.to)),
    true,
  ),
);

// ───────────── Line notes ─────────────

class NoteWidget extends WidgetType {
  constructor(readonly note: LineNote) {
    super();
  }
  eq(other: NoteWidget) {
    return other.note.text === this.note.text && other.note.title === this.note.title && other.note.tone === this.note.tone;
  }
  toDOM() {
    const note = el("span", "cm-df-note");
    note.dataset.tone = this.note.tone;
    note.title = this.note.title;
    const shown = el("span", "", this.note.text);
    shown.setAttribute("aria-hidden", "true");
    note.append(shown, el("span", "visually-hidden", this.note.title));
    return note;
  }
  ignoreEvent() {
    return false;
  }
}

const setNotes = StateEffect.define<readonly LineNote[]>();
const notesField = StateField.define<DecorationSet>({
  create: () => Decoration.none,
  update(notes, tr) {
    notes = notes.map(tr.changes);
    for (const e of tr.effects) {
      if (!e.is(setNotes)) continue;
      const doc = tr.state.doc;
      const marks = e.value
        .filter((n) => n.line >= 1 && n.line <= doc.lines)
        .sort((a, b) => a.line - b.line)
        .map((n) => Decoration.widget({ widget: new NoteWidget(n), side: 1 }).range(doc.line(n.line).to));
      notes = Decoration.set(marks, true);
    }
    return notes;
  },
  provide: (f) => EditorView.decorations.from(f),
});

// ───────────── The editor ─────────────

/**
 * Calls `moved` when anything before `element` in the page grows, shrinks, comes or goes: the
 * stages strip or a banner appearing above the editor. That moves the editor without resizing or
 * scrolling anything CodeMirror watches, so its tooltips, which live in the document's body, would
 * stay where they were over the wrong lines.
 */
function onMovedByLayout(element: HTMLElement, moved: () => void): () => void {
  if (typeof ResizeObserver !== "function") return () => {};
  const chain: HTMLElement[] = [];
  // Up to the app's root: what the body holds after it (popovers, toasts) can't move the editor.
  for (let node = element; node.parentElement && node.parentElement !== document.body; node = node.parentElement) chain.push(node);
  const sizes = new ResizeObserver(() => moved());
  const watch = () => {
    sizes.disconnect();
    for (const node of chain) for (let above = node.previousElementSibling; above; above = above.previousElementSibling) sizes.observe(above, { box: "border-box" });
  };
  const lists = new MutationObserver(() => {
    watch();
    moved();
  });
  for (const node of chain) lists.observe(node.parentElement!, { childList: true });
  watch();
  return () => {
    sizes.disconnect();
    lists.disconnect();
  };
}

function restore(initial: DockerfileEditorProps["initial"], extensions: Extension) {
  const snapshot = initial.snapshot as { doc?: unknown } | undefined;
  if (snapshot && snapshot.doc === initial.text) {
    try {
      return EditorState.fromJSON(snapshot, { extensions }, { history: historyField });
    } catch {
      // A snapshot from another version of the editor: start fresh.
    }
  }
  return EditorState.create({ doc: initial.text, extensions });
}

/**
 * The Dockerfile editor (docs/specs/dockerfile-editor.md, "The editor"): CodeMirror with Dockerfile
 * highlighting and folding, search and replace, multiple cursors, the checks as diagnostics with
 * Fix, Explain and Skip This Check, hover help for instructions, notes at the ends of lines, and a
 * status row under it. The workbench keys it by file, so it's made once per file.
 */
export function DockerfileEditor({ ref, label, initial, findings, checked, lineNotes, completion, status, statusEnd, onChange, onFix, onExplain, onAnnounce, onSnapshot }: DockerfileEditorProps) {
  const language = useT();
  const host = useRef<HTMLDivElement>(null);
  const position = useRef<HTMLSpanElement>(null);
  const view = useRef<EditorView | null>(null);
  const statusId = useId();
  const latest = useRef({ onChange, onFix, onExplain, onAnnounce, onSnapshot });
  latest.current = { onChange, onFix, onExplain, onAnnounce, onSnapshot };
  const parts = useMemo(() => ({ completion: new Compartment(), phrases: new Compartment(), label: new Compartment() }), []);
  const handlers = useMemo<Handlers>(
    () => ({ fix: (ids) => latest.current.onFix(ids), explain: (id) => latest.current.onExplain(id), announce: (m) => latest.current.onAnnounce(m) }),
    [],
  );
  const contentLabel = (name: string) => EditorView.contentAttributes.of({ "aria-label": name, "aria-describedby": statusId, translate: "no", tabindex: "0" });

  useEffect(() => {
    const writePosition = (state: EditorState) => {
      const head = state.selection.main.head;
      const line = state.doc.lineAt(head);
      const ranges = state.selection.ranges.length;
      if (position.current)
        position.current.textContent =
          ranges > 1
            ? t("dockerfileEditor.status.selections", "{{count}} selections", { count: ranges })
            : t("dockerfileEditor.status.position", "Ln {{line}}, Col {{column}}", { line: line.number, column: head - line.from + 1 });
    };
    const extensions: Extension = [
      lineNumbers(),
      foldGutter({
        // The app's chevrons, drawn in the gutter's ink, in place of CodeMirror's text glyphs.
        markerDOM: (open) => {
          const marker = el("span", "cm-df-fold");
          marker.dataset.open = String(open);
          marker.title = open ? t("dockerfileEditor.phrase.foldLine", "Fold line") : t("dockerfileEditor.phrase.unfoldLine", "Unfold line");
          return marker;
        },
      }),
      lintGutter(),
      highlightActiveLineGutter(),
      highlightSpecialChars(),
      history(),
      drawSelection(),
      dropCursor(),
      EditorState.allowMultipleSelections.of(true),
      indentUnit.of("    "),
      bracketMatching(),
      rectangularSelection(),
      crosshairCursor(),
      highlightActiveLine(),
      highlightSelectionMatches(),
      selectedText,
      search({ top: true }),
      tooltips({ parent: document.body }),
      dockerfile(),
      notesField,
      helpField,
      cardField,
      instructionHover,
      keymap.of([
        { key: "F8", run: (v) => moveToProblem(v, true, handlers.announce) },
        { key: "Shift-F8", run: (v) => moveToProblem(v, false, handlers.announce) },
        { key: "Mod-.", run: focusCard },
        { key: "Shift-Alt-f", run: (v) => formatDocument(v, handlers.announce) },
        { key: "Mod-g", mac: "Ctrl-g", run: gotoLine },
        {
          key: "Mod-h",
          mac: "Mod-Alt-f",
          run: (v) => {
            openSearchPanel(v);
            requestAnimationFrame(() => v.dom.querySelector<HTMLInputElement>(".cm-search input[name=replace]")?.focus());
            return true;
          },
        },
        { key: "Mod-Shift-Space", run: (v) => showHelp(v, handlers.announce) },
        {
          key: "Escape", // i18n-ignore: a key name
          run: (v) => {
            if (v.state.field(helpField)) v.dispatch({ effects: setHelp.of(null) });
            else if (v.state.field(cardField) != null) v.dispatch({ effects: setCard.of(null) });
            else return false;
            return true;
          },
        },
        ...searchKeymap,
        ...defaultKeymap,
        ...historyKeymap,
        ...foldKeymap,
        indentWithTab,
      ]),
      parts.completion.of(completion),
      parts.phrases.of(EditorState.phrases.of(editorPhrases(language))),
      parts.label.of(contentLabel(label)),
      EditorView.updateListener.of((u) => {
        if (u.docChanged) latest.current.onChange(u.state.doc.toString());
        if (u.docChanged || u.selectionSet) writePosition(u.state);
        // The frame around the editor, and what the accessibility audit looks for on a focused control:
        // the accent ring for the keyboard, a hairline for focus that follows a click, as a text field's.
        if (u.focusChanged) {
          u.view.dom.toggleAttribute("data-focus-within", u.view.hasFocus);
          u.view.dom.toggleAttribute("data-focus-ring", u.view.hasFocus && performance.now() - pointerAt > 600);
        }
      }),
    ];
    watchPointer();
    const v = new EditorView({ state: restore(initial, extensions), parent: host.current! });
    view.current = v;
    writePosition(v.state);
    const unwatch = onMovedByLayout(host.current!, () => repositionTooltips(v));
    // The dockerfile-editor flow reads how long the editor takes to be ready after the check arrives.
    const painted = requestAnimationFrame(() => performance.mark("df-editor:ready"));
    return () => {
      cancelAnimationFrame(painted);
      unwatch();
      latest.current.onSnapshot?.(v.state.toJSON({ history: historyField }));
      if (lastProblem?.view === v) lastProblem = null;
      v.destroy();
      view.current = null;
    };
    // The view lives as long as the component, which the workbench keys by file; later changes to
    // these arrive through the effects below.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    const v = view.current;
    if (!v || !findings || checked == null || v.state.doc.toString() !== checked) return;
    v.dispatch(setDiagnostics(v.state, toDiagnostics(v.state.doc, findings, handlers)));
  }, [findings, checked, handlers]);

  useEffect(() => {
    view.current?.dispatch({ effects: setNotes.of(lineNotes) });
  }, [lineNotes]);

  useEffect(() => {
    view.current?.dispatch({ effects: parts.completion.reconfigure(completion) });
  }, [completion, parts]);

  useEffect(() => {
    view.current?.dispatch({ effects: parts.phrases.reconfigure(EditorState.phrases.of(editorPhrases(language))) });
  }, [language, parts]);

  useEffect(() => {
    view.current?.dispatch({ effects: parts.label.reconfigure(contentLabel(label)) });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [label, statusId, parts]);

  useImperativeHandle(
    ref,
    (): DockerfileEditorHandle => {
      const moveTo = (line: number, focus: boolean) => {
        const v = view.current;
        if (!v) return;
        const at = v.state.doc.line(Math.min(Math.max(line, 1), v.state.doc.lines));
        const pos = at.from + /^\s*/.exec(at.text)![0].length;
        v.dispatch({ selection: { anchor: pos }, effects: EditorView.scrollIntoView(pos, { y: "center" }) });
        if (focus) v.focus();
      };
      return {
        replace: (text) => void (view.current && replaceAll(view.current, text, "input.fix")),
        jump: (line) => moveTo(line, true),
        reveal: (line) => moveTo(line, false),
      showStage: (line) => {
        const v = view.current;
        if (!v) return;
        const doc = v.state.doc;
        const effects: StateEffect<unknown>[] = [];
        foldedRanges(v.state).between(0, doc.length, (from, to) => void effects.push(unfoldEffect.of({ from, to })));
        if (line != null) {
          for (const stage of structureOf(doc).stages) {
            if (stage.line === line || stage.endLine <= stage.line || stage.endLine > doc.lines) continue;
            effects.push(foldEffect.of({ from: doc.line(stage.line).to, to: doc.line(stage.endLine).to }));
          }
          if (line <= doc.lines) effects.push(EditorView.scrollIntoView(doc.line(line).from, { y: "start" }));
        }
        v.dispatch({ effects });
      },
        format: () => void (view.current && formatDocument(view.current, handlers.announce)),
        skip: (check) => void (view.current && skipInFile(view.current, check, handlers.announce)),
        focus: () => view.current?.focus(),
        undo: () => void (view.current && undo(view.current)),
        redo: () => void (view.current && redo(view.current)),
        text: () => view.current?.state.doc.toString() ?? initial.text,
      };
    },
    [handlers, initial.text],
  );

  return (
    <div className="df-editor">
      <div className="df-editor-host" ref={host} />
      <div className="df-status">
        <span id={statusId} className="df-status-check">
          {status}
        </span>
        <span className="df-status-end">
          {statusEnd}
          <span ref={position} className="df-status-position num" />
        </span>
      </div>
    </div>
  );
}
