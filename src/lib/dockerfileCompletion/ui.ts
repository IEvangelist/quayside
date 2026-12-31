/**
 * How completion looks and what it shows beside an option: options for images and tags, the info
 * panel, the footer that says which registries didn't answer, and the theme, all from Quayside's
 * tokens so light, dark, forced colors and the text size follow the app.
 */
import { completionStatus, type Completion } from "@codemirror/autocomplete";
import { EditorState, StateEffect, StateField } from "@codemirror/state";
import { EditorView, ViewPlugin, type ViewUpdate } from "@codemirror/view";
import { formatBytes, formatCompact, formatRelative } from "../format";
import { t } from "../i18n";
import { hostLabel, isHost, tierOf, type ImageSuggestion, type TagSuggestion } from "../imageSuggest";
import { formatList } from "../lists";

/** Options that open the list again once accepted: a flag that takes a value, a folder, a registry's host. */
export const reopen = new WeakSet<Completion>();

export interface InfoParts {
  text?: string;
  code?: string;
  rows?: [label: string, value: string][];
  note?: string;
}

/** The panel beside the selected option: a sentence, a code sample and label/value rows. */
export function info(parts: InfoParts): HTMLElement {
  const dom = document.createElement("div");
  dom.className = "cm-df-info";
  if (parts.text) {
    const p = document.createElement("p");
    p.textContent = parts.text;
    dom.append(p);
  }
  if (parts.code) {
    const pre = document.createElement("pre");
    const code = document.createElement("code");
    code.textContent = parts.code;
    pre.append(code);
    dom.append(pre);
  }
  if (parts.rows?.length) {
    const dl = document.createElement("dl");
    for (const [label, value] of parts.rows) {
      const dt = document.createElement("dt");
      dt.textContent = label;
      const dd = document.createElement("dd");
      dd.textContent = value;
      dl.append(dt, dd);
    }
    dom.append(dl);
  }
  if (parts.note) {
    const p = document.createElement("p");
    p.className = "cm-df-note";
    p.textContent = parts.note;
    dom.append(p);
  }
  return dom;
}

const BOOST: Record<number, number> = { 4: 70, 3: 50, 2: 30, 1: 15, 0: 0 };

/** Where an image came from, in a few words. */
export function sourceDetail(s: ImageSuggestion): string {
  switch (s.source) {
    case "local":
      return t("dockerfileCompletion.detail.local", "On this engine");
    case "registry":
    case "host":
      return s.registry ? t("dockerfileCompletion.detail.signedIn", "Signed in") : t("dockerfileCompletion.detail.registry", "Registry");
    case "builtin":
    case "hub": {
      const first = s.name.split("/")[0];
      if (s.name.includes("/") && isHost(first)) return hostLabel(first);
      return s.official ? t("dockerfileCompletion.detail.official", "Official image") : hostLabel(null);
    }
    case "quay":
      return hostLabel("quay.io");
    case "mcr":
      return hostLabel("mcr.microsoft.com");
    case "ghcr":
      return hostLabel("ghcr.io");
    default:
      return "";
  }
}

/** An image's option. `index` keeps `rankImages`' order among images that match equally well. */
export function imageOption(s: ImageSuggestion, index: number, detail?: string): Completion {
  const popularity = s.pulls ? Math.min(9, Math.floor(Math.log10(s.pulls + 1))) : 0;
  const rows: [string, string][] = [];
  if (s.pulls) rows.push([t("dockerfileCompletion.info.pulls", "Pulls"), formatCompact(s.pulls)]);
  const option: Completion = {
    label: s.name,
    type: s.source === "stage" ? "class" : "type",
    detail: detail ?? sourceDetail(s),
    boost: BOOST[tierOf(s)] + popularity,
    sortText: String(index).padStart(4, "0"),
    info: s.about || rows.length ? () => info({ text: s.about, rows }) : undefined,
  };
  if (s.source === "host") reopen.add(option);
  return option;
}

/** A tag's option. `index` keeps `sortTags`' order among tags that match equally well. */
export function tagOption(tag: TagSuggestion, index: number, boost = 0): Completion {
  const when = tag.updated ? formatRelative(Date.parse(tag.updated) / 1000) : null;
  const size = tag.sizeBytes ? formatBytes(tag.sizeBytes) : null;
  const detail =
    tag.source === "local"
      ? t("dockerfileCompletion.detail.local", "On this engine")
      : when && size
        ? t("dockerfileCompletion.detail.tag", "{{when}} · {{size}}", { when, size })
        : (when ?? size ?? undefined);
  const rows: [string, string][] = [];
  if (when) rows.push([tag.source === "local" ? t("dockerfileCompletion.info.built", "Built") : t("dockerfileCompletion.info.pushed", "Pushed"), when]);
  if (size) rows.push([t("dockerfileCompletion.info.size", "Size"), size]);
  if (tag.platforms.length) rows.push([t("dockerfileCompletion.info.platforms", "Platforms"), formatList(tag.platforms)]);
  return {
    label: tag.name,
    type: "constant",
    detail,
    boost,
    sortText: String(index).padStart(4, "0"),
    info: rows.length ? () => info({ rows, note: tag.native ? undefined : t("dockerfileCompletion.info.otherPlatform", "Not built for this computer's platform") }) : undefined,
  };
}

// ───────────── The footer ─────────────

export interface Notice {
  /** Registries still being asked. */
  pending: string[];
  /** Registries that couldn't be reached or refused. */
  failed: string[];
}

export const setNotice = StateEffect.define<Notice | null>();

/** What the footer says while the list is open; cleared when it closes. */
export const noticeField = StateField.define<Notice | null>({
  create: () => null,
  update(value, tr) {
    for (const e of tr.effects) if (e.is(setNotice)) value = e.value;
    return completionStatus(tr.state) === null ? null : value;
  },
});

/** Tells the footer what's happening, after the current update. */
export function notify(view: EditorView | undefined, notice: Notice | null) {
  if (!view) return;
  queueMicrotask(() => {
    if (!view.dom.isConnected || view.state.field(noticeField, false) === undefined) return;
    view.dispatch({ effects: setNotice.of(notice) });
  });
}

export function noticeText(notice: Notice | null): string {
  if (!notice) return "";
  if (notice.failed.length) {
    return t(
      "dockerfileCompletion.footer.failed",
      { one: "{{registries}} couldn't be reached or refused, so it adds nothing here.", other: "{{registries}} couldn't be reached or refused, so they add nothing here." },
      { count: notice.failed.length, registries: formatList(notice.failed) },
    );
  }
  if (notice.pending.length) return t("dockerfileCompletion.footer.pending", "Asking {{registries}}…", { registries: formatList(notice.pending) });
  return "";
}

/** Writes the notice under the completion list, which CodeMirror builds and removes on its own. */
const footer = ViewPlugin.fromClass(
  class {
    constructor(readonly view: EditorView) {}
    update(update: ViewUpdate) {
      if (update.state.field(noticeField) === update.startState.field(noticeField) && completionStatus(update.state) === completionStatus(update.startState)) return;
      this.view.requestMeasure({ read: () => null, write: () => this.sync(), key: this });
    }
    sync() {
      const id = this.view.contentDOM.getAttribute("aria-controls");
      const list = id ? (this.view.root as Document | ShadowRoot).getElementById?.(id) : null;
      const tooltip = list?.parentElement;
      if (!tooltip) return;
      const text = noticeText(this.view.state.field(noticeField));
      let el = tooltip.querySelector<HTMLElement>(":scope > .cm-df-notice");
      if (!text) {
        el?.remove();
        return;
      }
      if (!el) {
        el = document.createElement("div");
        el.className = "cm-df-notice";
        el.setAttribute("role", "status");
        tooltip.append(el);
      }
      if (el.textContent !== text) el.textContent = text;
    }
  },
);

// ───────────── Theme ─────────────

const theme = EditorView.theme({
  ".cm-tooltip.cm-tooltip-autocomplete": {
    background: "var(--surface-2)",
    border: "var(--hairline) solid var(--line)",
    borderRadius: "var(--r3)",
    boxShadow: "var(--shadow-pop)",
    padding: "var(--s1)",
    color: "var(--ink)",
    fontFamily: "var(--font-ui)",
  },
  ".cm-tooltip.cm-tooltip-autocomplete > ul": {
    fontFamily: "var(--font-ui)",
    maxHeight: "min(18rem, 45vh)",
    minWidth: "18rem",
    maxWidth: "min(40rem, 80vw)",
  },
  ".cm-tooltip.cm-tooltip-autocomplete > ul > li": {
    display: "flex",
    alignItems: "baseline",
    gap: "var(--s3)",
    padding: "var(--s0) var(--s2)",
    borderRadius: "var(--r1)",
    lineHeight: "var(--leading-snug)",
    cursor: "pointer",
  },
  ".cm-tooltip.cm-tooltip-autocomplete > ul > li[aria-selected]": {
    background: "var(--accent-soft)",
    color: "var(--ink)",
  },
  ".cm-tooltip.cm-tooltip-autocomplete > ul > completion-section": {
    color: "var(--ink-3)",
    fontSize: "var(--text-xs)",
    borderBottom: "var(--hairline) solid var(--line)",
  },
  ".cm-completionLabel": {
    fontFamily: "var(--font-mono)",
    fontSize: "var(--text-sm)",
    whiteSpace: "nowrap",
    overflow: "hidden",
    textOverflow: "ellipsis",
  },
  ".cm-completionMatchedText": {
    textDecoration: "none",
    fontWeight: "var(--weight-bold)",
  },
  ".cm-completionDetail": {
    marginLeft: "auto",
    paddingLeft: "var(--s3)",
    fontStyle: "normal",
    color: "var(--ink-3)",
    fontSize: "var(--text-xs)",
    whiteSpace: "nowrap",
  },
  ".cm-tooltip.cm-completionInfo": {
    background: "var(--surface-2)",
    border: "var(--hairline) solid var(--line)",
    borderRadius: "var(--r3)",
    boxShadow: "var(--shadow-pop)",
    padding: "var(--s2) var(--s3)",
    maxWidth: "min(26rem, 60vw)",
    color: "var(--ink-2)",
    fontFamily: "var(--font-ui)",
    fontSize: "var(--text-sm)",
  },
  ".cm-df-info p, .cm-df-hover p": { margin: "0 0 var(--s1)" },
  ".cm-df-info pre, .cm-df-hover pre": {
    margin: "0 0 var(--s1)",
    fontFamily: "var(--font-mono)",
    fontSize: "var(--text-xs)",
    whiteSpace: "pre-wrap",
    color: "var(--ink)",
  },
  ".cm-df-info dl, .cm-df-hover dl": {
    display: "grid",
    gridTemplateColumns: "auto minmax(0, 1fr)",
    gap: "var(--s0) var(--s3)",
    margin: "0",
  },
  ".cm-df-info dt, .cm-df-hover dt": { color: "var(--ink-3)" },
  ".cm-df-info dd, .cm-df-hover dd": { margin: "0", color: "var(--ink)", overflowWrap: "anywhere" },
  ".cm-df-note": { color: "var(--warn)" },
  ".cm-df-notice": {
    borderTop: "var(--hairline) solid var(--line)",
    marginTop: "var(--s1)",
    padding: "var(--s1) var(--s2) 0",
    color: "var(--ink-3)",
    fontSize: "var(--text-xs)",
    maxWidth: "min(40rem, 80vw)",
  },
  ".cm-tooltip.cm-tooltip-hover": {
    background: "var(--surface-2)",
    border: "var(--hairline) solid var(--line)",
    borderRadius: "var(--r3)",
    boxShadow: "var(--shadow-pop)",
    color: "var(--ink-2)",
  },
  ".cm-df-hover": {
    padding: "var(--s2) var(--s3)",
    maxWidth: "min(26rem, 70vw)",
    fontFamily: "var(--font-ui)",
    fontSize: "var(--text-sm)",
  },
  ".cm-df-hover-title": {
    fontFamily: "var(--font-mono)",
    color: "var(--ink)",
    marginBottom: "var(--s1)",
    overflowWrap: "anywhere",
  },
  "@media (forced-colors: active)": {
    // i18n-ignore: system colors
    ".cm-tooltip.cm-tooltip-autocomplete > ul > li[aria-selected]": { background: "Highlight", color: "HighlightText" },
    ".cm-tooltip.cm-tooltip-autocomplete, .cm-tooltip.cm-completionInfo, .cm-tooltip.cm-tooltip-hover": { border: "var(--hairline) solid CanvasText" },
  },
});

/** What CodeMirror says itself in the completion list, in the window's language. */
const phrases = () => EditorState.phrases.of({ Completions: t("dockerfileCompletion.phrase.completions", "Completions") });

export const completionUi = () => [noticeField, footer, theme, phrases()];
