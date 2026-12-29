import { useQuery } from "@tanstack/react-query";
import { openUrl } from "@tauri-apps/plugin-opener";
import DOMPurify from "dompurify";
import { Copy, Download, ExternalLink, FileWarning } from "lucide-react";
import { marked } from "marked";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { api, type FileEntry, type FileSource } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useActiveKind } from "../lib/engine";
import { describeAccess, fileType, looksBinary, previewLimit, type FileType } from "../lib/fileTypes";
import { formatBytes, formatCount, formatDateTime, formatRelative } from "../lib/format";
import { canHighlight, highlight } from "../lib/highlight";
import { useT } from "../lib/i18n";
import { Button, IconButton, Segmented } from "./ui";

/** Highlighting very large files freezes the UI for seconds; past this, show plain text. */
const HIGHLIGHT_LIMIT = 256 << 10;

function prettyJson(text: string) {
  try {
    return JSON.stringify(JSON.parse(text), null, 2);
  } catch {
    return null;
  }
}

/** Indents XML one tag per line. Good enough to read config; not a validating formatter. */
function prettyXml(text: string) {
  if (!/^\s*</.test(text) || text.length > 1 << 20) return null;
  let depth = 0;
  return text
    .replace(/>\s*</g, ">\n<")
    .split("\n")
    .map((line) => {
      const trimmed = line.trim();
      if (/^<\/[^>]+>$/.test(trimmed)) depth = Math.max(0, depth - 1);
      const out = "  ".repeat(depth) + trimmed;
      if (/^<[^!?/][^>]*[^/]>$/.test(trimmed) && !/^<([^\s>]+)[^>]*>.*<\/\1>$/.test(trimmed)) depth++;
      return out;
    })
    .join("\n");
}

function hexDump(bytes: Uint8Array) {
  const rows: { offset: string; hex: string; ascii: string }[] = [];
  for (let i = 0; i < bytes.length; i += 16) {
    const chunk = bytes.subarray(i, i + 16);
    rows.push({
      offset: i.toString(16).padStart(8, "0"),
      hex: Array.from(chunk, (b) => b.toString(16).padStart(2, "0")).join(" "),
      ascii: Array.from(chunk, (b) => (b >= 0x20 && b < 0x7f ? String.fromCharCode(b) : "·")).join(""),
    });
  }
  return rows;
}

function useObjectUrl(bytes: Uint8Array | undefined, mime: string | undefined) {
  const [url, setUrl] = useState<string | null>(null);
  useEffect(() => {
    if (!bytes || !mime) return;
    const next = URL.createObjectURL(new Blob([bytes as BlobPart], { type: mime }));
    setUrl(next);
    return () => URL.revokeObjectURL(next);
  }, [bytes, mime]);
  return url;
}

/** FNV-1a over the whole string, so highlight cache keys differ whenever the text does. */
export function textHash(text: string) {
  let h = 0x811c9dc5;
  for (let i = 0; i < text.length; i++) {
    h ^= text.charCodeAt(i);
    h = Math.imul(h, 0x01000193);
  }
  return (h >>> 0).toString(16);
}

/** Highlighted, line-numbered code. `mark` (1-based) tints one line, such as the one a build failed on. */
export function CodeView({ text, lang, mark }: { text: string; lang: string | undefined; mark?: number | null }) {
  const highlightable = canHighlight(lang) && text.length <= HIGHLIGHT_LIMIT;
  const html = useQuery({
    queryKey: ["highlight", lang, text.length, textHash(text)],
    queryFn: () => highlight(text, lang!),
    enabled: highlightable,
    staleTime: Infinity,
    gcTime: 60_000,
  });
  const lines = useMemo(() => text.split("\n").length, [text]);
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const all = ref.current?.querySelectorAll<HTMLElement>(".line") ?? [];
    all.forEach((el, i) => {
      if (mark === i + 1) el.dataset.mark = "";
      else delete el.dataset.mark;
    });
    if (mark) all[mark - 1]?.scrollIntoView({ block: "nearest" });
  }, [mark, html.data]);
  return (
    <div className="preview-code" ref={ref} style={{ "--gutter": `${String(lines).length + 1}ch` } as React.CSSProperties}>
      {highlightable && html.data ? (
        // Shiki escapes the file's text; the markup is its own spans.
        <div className="preview-shiki" dangerouslySetInnerHTML={{ __html: html.data }} />
      ) : (
        <pre className="preview-plain">
          <code>
            {text.split("\n").map((line, i) => (
              <span key={i} className="line">
                {line}
                {"\n"}
              </span>
            ))}
          </code>
        </pre>
      )}
    </div>
  );
}

/** Sanitized, rendered Markdown; links open in the browser. */
export function MarkdownView({ text }: { text: string }) {
  const html = useMemo(() => DOMPurify.sanitize(marked.parse(text, { async: false, gfm: true }) as string, { USE_PROFILES: { html: true } }), [text]);
  return (
    <div
      className="preview-markdown"
      onClick={(e) => {
        const a = (e.target as Element).closest("a");
        if (!a) return;
        e.preventDefault();
        const href = a.getAttribute("href") ?? "";
        if (/^https?:\/\//.test(href)) void openUrl(href);
      }}
      dangerouslySetInnerHTML={{ __html: html }}
    />
  );
}

function HexView({ bytes }: { bytes: Uint8Array }) {
  const t = useT();
  const rows = useMemo(() => hexDump(bytes), [bytes]);
  return (
    <div className="preview-hex mono" role="table" aria-label={t("filePreview.hex.label", "Hex view")}>
      {rows.map((r) => (
        <div key={r.offset} role="row" className="preview-hex-row">
          <span role="cell" className="preview-hex-offset">
            {r.offset}
          </span>
          <span role="cell">{r.hex}</span>
          <span role="cell" className="preview-hex-ascii">
            {r.ascii}
          </span>
        </div>
      ))}
    </div>
  );
}

type View = "preview" | "source" | "hex";

/**
 * Shows a file from a container or volume: highlighted code and config, formatted JSON and XML,
 * rendered Markdown, images, audio and video, or a hex view for anything binary. Reads are capped,
 * so a huge file shows its beginning rather than stalling the app.
 */
export function FilePreview({
  source,
  dir,
  entry,
  onDownload,
  nav,
}: {
  source: FileSource;
  dir: string;
  entry: FileEntry;
  /** Absent when files can't be copied to this computer from the engine (Podman on another computer). */
  onDownload?: () => void;
  /** Previous/next controls, shown at the end of the header. */
  nav?: ReactNode;
}) {
  const t = useT();
  const engine = useActiveKind();
  const { notify } = useActivity();
  const type: FileType = fileType(entry);
  const path = dir === "/" ? `/${entry.name}` : `${dir}/${entry.name}`;
  const limit = previewLimit(type.preview);
  const tooBig = (type.preview === "image" || type.preview === "audio" || type.preview === "video" || type.preview === "svg") && entry.size > limit;
  const read = useQuery({
    queryKey: [engine, "file-bytes", source, path, entry.modified, entry.size, limit],
    queryFn: async () => new Uint8Array(await api.readFile(engine, source, path, limit)),
    enabled: !tooBig && entry.kind !== "other",
    staleTime: 30_000,
    gcTime: 60_000,
    retry: false,
  });

  const bytes = read.data;
  const binary = useMemo(() => (bytes && (type.preview === "text" || type.preview === "markdown") ? looksBinary(bytes) : false), [bytes, type.preview]);
  const text = useMemo(() => (bytes && !binary && (type.preview === "text" || type.preview === "markdown" || type.preview === "svg") ? new TextDecoder().decode(bytes) : ""), [bytes, binary, type.preview]);
  const formatted = useMemo(() => (type.lang === "json" ? prettyJson(text) : type.lang === "xml" && type.preview !== "svg" ? prettyXml(text) : null), [text, type]);
  const mediaUrl = useObjectUrl(bytes, type.mime);

  const rich = type.preview === "markdown" || type.preview === "svg" || formatted !== null;
  const [view, setView] = useState<View>("preview");
  useEffect(() => setView("preview"), [path]);
  const truncated = !!bytes && entry.size > bytes.length;
  // Count what's on screen: a one-line JSON file formatted into 40 lines has 40.
  const shown = view === "preview" && formatted !== null ? formatted : text;
  const lines = useMemo(() => (shown && view !== "hex" ? shown.split("\n").length - (shown.endsWith("\n") ? 1 : 0) : 0), [shown, view]);
  const [dims, setDims] = useState<{ w: number; h: number } | null>(null);
  useEffect(() => setDims(null), [path]);
  const measure = (e: React.SyntheticEvent<HTMLImageElement>) => setDims({ w: e.currentTarget.naturalWidth, h: e.currentTarget.naturalHeight });

  const body = () => {
    if (tooBig) {
      return (
        <PreviewNote>
          {t("filePreview.tooBig", "This {{kind}} is {{size}}, too large to preview here. Open it or download it instead.", { kind: type.label.toLowerCase(), size: formatBytes(entry.size) })}
        </PreviewNote>
      );
    }
    if (entry.kind === "other") return <PreviewNote>{t("filePreview.special", "This is a special file (a device, socket or pipe), so it has no contents to show.")}</PreviewNote>;
    if (read.isPending) return <div className="preview-loading skeleton" aria-label={t("filePreview.loading", "Loading preview")} />;
    if (read.error) return <PreviewNote tone="warn">{read.error.message}</PreviewNote>;
    if (!bytes) return null;
    if (bytes.length === 0) return <PreviewNote>{t("filePreview.empty", "This file is empty.")}</PreviewNote>;
    if (view === "hex" || type.preview === "binary" || binary) return <HexView bytes={bytes.subarray(0, 16 << 10)} />;
    switch (type.preview) {
      case "image":
        return mediaUrl && <img className="preview-image" src={mediaUrl} alt={entry.name} onLoad={measure} />;
      case "svg":
        // An <img> renders SVG without running any script it contains.
        return view === "source" ? <CodeView text={text} lang="xml" /> : mediaUrl && <img className="preview-image" src={mediaUrl} alt={entry.name} onLoad={measure} />;
      case "audio":
        return mediaUrl && <audio className="preview-audio" src={mediaUrl} controls aria-label={entry.name} />;
      case "video":
        return mediaUrl && <video className="preview-video" src={mediaUrl} controls aria-label={entry.name} />;
      case "markdown":
        return view === "source" ? <CodeView text={text} lang="markdown" /> : <MarkdownView text={text} />;
      default:
        return <CodeView text={view === "preview" && formatted ? formatted : text} lang={type.lang} />;
    }
  };

  const Icon = type.icon;
  return (
    <section className="preview" tabIndex={-1} aria-label={t("filePreview.label", "Preview of {{name}}", { name: entry.name })}>
      <header className="preview-head">
        <Icon size={18} className="files-icon" data-tone={type.tone} aria-hidden="true" />
        <h3 className="preview-name truncate" title={path} translate="no">
          {entry.name}
        </h3>
        <span className="toolbar-spacer" />
        {!tooBig && bytes && bytes.length > 0 && !(type.preview === "binary" || binary) && (
          <Segmented<View>
            label={t("filePreview.view.label", "View")}
            value={view}
            onChange={setView}
            options={[
              {
                id: "preview",
                label: rich
                  ? formatted !== null
                    ? t("filePreview.view.formatted", "Formatted")
                    : t("filePreview.view.preview", "Preview")
                  : t("filePreview.view.text", "Text"),
              },
              ...(rich ? [{ id: "source" as View, label: formatted !== null ? t("filePreview.view.raw", "Raw") : t("filePreview.view.source", "Source") }] : []),
              { id: "hex", label: t("filePreview.view.hex", "Hex") },
            ]}
          />
        )}
        <span className="preview-divider" aria-hidden="true" />
        <IconButton
          size="sm"
          icon={Copy}
          label={t("filePreview.copyPath", "Copy path")}
          onPress={() => void navigator.clipboard.writeText(path).then(() => notify({ tone: "ok", title: t("filePreview.copiedPath", "Copied path") }, "info"))}
        />
        {onDownload && <IconButton size="sm" icon={Download} label={t("filePreview.download", "Download…")} onPress={onDownload} />}
        <Button
          size="sm"
          icon={ExternalLink}
          onPress={() =>
            void api
              .openFileExternally(engine, source, path)
              .catch((e: { message: string }) => notify({ tone: "danger", title: t("filePreview.openFailed", "Couldn't open {{name}}", { name: entry.name }), description: e.message }, "failure"))
          }
        >
          {t("filePreview.open", "Open")}
        </Button>
        {nav}
      </header>
      {truncated && view !== "hex" && type.preview !== "image" && (
        <p className="preview-truncated">
          {t("filePreview.truncated", "Showing the first {{shown}} of {{total}}. Open or download the file for all of it.", { shown: formatBytes(bytes!.length), total: formatBytes(entry.size) })}
        </p>
      )}
      <div className="preview-body" tabIndex={0} aria-label={t("filePreview.contents", "Contents of {{name}}", { name: entry.name })}>
        {body()}
      </div>
      <footer className="preview-foot">
        <span>{type.label}</span>
        {lines > 0 && (
          <span className="num">
            {truncated ? t("filePreview.foot.linesMore", "{{count}}+ lines", { count: lines }) : t("filePreview.foot.lines", { one: "{{count}} line", other: "{{count}} lines" }, { count: lines })}
          </span>
        )}
        {dims && <span className="num">{`${formatCount(dims.w)} × ${formatCount(dims.h)} px`}</span>}
        <span className="toolbar-spacer" />
        <span>{describeAccess(entry.mode, false).label}</span>
        <span className="num">{formatBytes(entry.size)}</span>
        <span title={formatDateTime(entry.modified)}>{t("filePreview.foot.modified", "Modified {{when}}", { when: formatRelative(entry.modified) })}</span>
      </footer>
    </section>
  );
}

function PreviewNote({ children, tone }: { children: React.ReactNode; tone?: "warn" }) {
  return (
    <p className="preview-note" data-tone={tone}>
      <FileWarning size={16} aria-hidden="true" />
      <span>{children}</span>
    </p>
  );
}
