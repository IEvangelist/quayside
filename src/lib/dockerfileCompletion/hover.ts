/**
 * Hovers that completion's data answers: an image on a FROM line (when its tag was pushed, its size
 * and platforms, whether the engine has it and the latest scan's counts), and a variable (where
 * it's declared and its default). Registries are asked through the same cache as completion, and
 * only while the registry suggestions setting is on.
 */
import { hoverTooltip, type EditorView, type Tooltip } from "@codemirror/view";
import type { EngineKind, ScanReport } from "../api";
import { formatBytes, formatRelative } from "../format";
import { t } from "../i18n";
import { builtInAbout, cachedTags, engineImages, parseReference, remoteTags, sameImage, scanReports, shortName, tagDetails } from "../imageSuggest";
import { formatList } from "../lists";
import { declsInScope, Kind, modelOf, words } from "./model";
import { DECLARE_FIRST, PREDEFINED_ARGS } from "./vocab";

export interface HoverDeps {
  engine: () => EngineKind | null;
  enabled: () => boolean;
}

function card(title: string, text: string | null, rows: [string, string][], note?: string | null): HTMLElement {
  const dom = document.createElement("div");
  dom.className = "cm-df-hover";
  const head = document.createElement("div");
  head.className = "cm-df-hover-title";
  head.textContent = title;
  dom.append(head);
  if (text) {
    const p = document.createElement("p");
    p.textContent = text;
    dom.append(p);
  }
  if (rows.length) {
    const dl = document.createElement("dl");
    for (const [label, value] of rows) {
      const dt = document.createElement("dt");
      dt.textContent = label;
      const dd = document.createElement("dd");
      dd.textContent = value;
      dl.append(dt, dd);
    }
    dom.append(dl);
  }
  if (note) {
    const p = document.createElement("p");
    p.className = "cm-df-info-note";
    p.textContent = note;
    dom.append(p);
  }
  return dom;
}

/** The image a FROM line names at `pos`, with where it is; null elsewhere. */
export function imageAt(view: { state: EditorView["state"] }, pos: number): { text: string; from: number; to: number; line: number } | null {
  const line = view.state.doc.lineAt(pos);
  const model = modelOf(view.state.doc);
  const owner = model.owner[line.number - 1];
  if (owner < 0 || model.kinds[line.number - 1] !== Kind.Instruction || model.instructions[owner].keyword !== "FROM") return null;
  let offset = 0;
  let seen = 0;
  for (const word of words(line.text)) {
    const start = line.text.indexOf(word, offset);
    offset = start + word.length;
    if (seen++ === 0 || word.startsWith("--")) continue;
    const from = line.from + start;
    const to = from + word.length;
    return pos >= from && pos <= to && !word.includes("$") ? { text: word, from, to, line: line.number } : null;
  }
  return null;
}

/** The latest scan's counts in a sentence. */
export function scanLine(report: ScanReport): string {
  const s = report.summary;
  const when = formatRelative(report.scannedMs / 1000);
  const parts = [
    s.critical && t("dockerfileCompletion.hover.critical", { one: "{{count}} critical", other: "{{count}} critical" }, { count: s.critical }),
    s.high && t("dockerfileCompletion.hover.high", { one: "{{count}} high", other: "{{count}} high" }, { count: s.high }),
    s.medium && t("dockerfileCompletion.hover.medium", { one: "{{count}} medium", other: "{{count}} medium" }, { count: s.medium }),
    s.low && t("dockerfileCompletion.hover.low", { one: "{{count}} low", other: "{{count}} low" }, { count: s.low }),
  ].filter((p): p is string => !!p);
  return parts.length
    ? t("dockerfileCompletion.hover.scan", "{{counts}}, scanned {{when}}", { counts: formatList(parts), when })
    : t("dockerfileCompletion.hover.scanClean", "Nothing known, scanned {{when}}", { when });
}

/** The hover card for an image on a FROM line. */
export async function imageCard(text: string, deps: HoverDeps): Promise<HTMLElement> {
  const ref = parseReference(text);
  const repo = ref.host ? `${ref.host}/${ref.path}` : ref.path;
  const tag = ref.tag || "latest";
  const engine = deps.engine();
  const online = deps.enabled();
  const [images, tags, reports] = await Promise.all([
    engine ? engineImages(engine) : Promise.resolve([]),
    online ? remoteTags(repo, engine) : Promise.resolve(cachedTags(repo, engine) ?? null),
    engine ? scanReports(engine) : Promise.resolve([] as ScanReport[]),
  ]);
  const rows: [string, string][] = [];
  let found = tags?.ok ? tags.value.find((t) => t.name === tag) : undefined;
  if (!found && online && !ref.digest) {
    const details = await tagDetails(`${repo}:${tag}`);
    if (details?.ok) found = { name: tag, source: "registry", updated: details.value.created, sizeBytes: details.value.size, platforms: details.value.platforms, native: true };
  }
  if (found?.updated) rows.push([t("dockerfileCompletion.info.pushed", "Pushed"), formatRelative(Date.parse(found.updated) / 1000)]);
  if (found?.sizeBytes) rows.push([t("dockerfileCompletion.info.size", "Size"), formatBytes(found.sizeBytes)]);
  if (found?.platforms.length) rows.push([t("dockerfileCompletion.info.platforms", "Platforms"), formatList(found.platforms)]);
  const local = images.find((i) => i.repository && sameImage(`${shortName(i.repository)}:${i.tag ?? "latest"}`, `${repo}:${tag}`));
  if (engine) rows.push([t("dockerfileCompletion.hover.onEngine", "On this engine"), local ? formatBytes(local.sizeBytes) : t("dockerfileCompletion.hover.notPulled", "Not pulled yet")]);
  const report = reports.find((r) => sameImage(r.image, `${repo}:${tag}`));
  if (report) rows.push([t("dockerfileCompletion.hover.lastScan", "Last scan"), scanLine(report)]);
  if (ref.digest) rows.push([t("dockerfileCompletion.hover.pinned", "Pinned to"), ref.digest]);
  const note = online ? null : t("dockerfileCompletion.hover.offline", "Turn on registry suggestions in Settings > Builds to see when it was pushed and what it runs on.");
  return card(text, builtInAbout(repo), rows, note);
}

export function imageHover(deps: HoverDeps) {
  return hoverTooltip(
    async (view, pos): Promise<Tooltip | null> => {
      const target = imageAt(view, pos);
      if (!target) return null;
      const model = modelOf(view.state.doc);
      const stage = model.stages.find((s) => s.name === target.text && s.line < target.line);
      const dom = stage
        ? card(target.text, t("dockerfileCompletion.hover.stage", "The stage named on line {{line}}", { line: stage.line }), [])
        : await imageCard(target.text, deps).catch(() => card(target.text, builtInAbout(parseReference(target.text).path), []));
      return { pos: target.from, end: target.to, above: true, create: () => ({ dom }) };
    },
    { hoverTime: 350 },
  );
}

/** The variable at `pos`, `$NAME` or `${NAME…}`, with where it is. */
export function variableAt(text: string, offset: number, escape: string): { name: string; from: number; to: number } | null {
  const re = /\$\{([A-Za-z_][A-Za-z0-9_]*)[^}\s]*\}?|\$([A-Za-z_][A-Za-z0-9_]*)/g;
  for (let m = re.exec(text); m; m = re.exec(text)) {
    if (m.index > offset) break;
    if (text[m.index - 1] === escape) continue;
    const to = m.index + m[0].length;
    if (offset <= to) return { name: m[1] ?? m[2], from: m.index, to };
  }
  return null;
}

export const variableHover = hoverTooltip((view, pos): Tooltip | null => {
  const line = view.state.doc.lineAt(pos);
  const model = modelOf(view.state.doc);
  const kind = model.kinds[line.number - 1];
  if (kind === Kind.Comment || kind === Kind.Directive) return null;
  const found = variableAt(line.text, pos - line.from, model.escape);
  if (!found) return null;
  const { name } = found;
  const decl = declsInScope(model, line.number).find((d) => d.name === name);
  const owner = model.owner[line.number - 1];
  const onFrom = owner >= 0 && model.instructions[owner].keyword === "FROM";
  const predefined = PREDEFINED_ARGS.find((a) => a.name === name);
  let text: string;
  const rows: [string, string][] = [];
  let note: string | null = null;
  if (decl) {
    text =
      decl.kind === "ARG"
        ? t("dockerfileCompletion.hover.argDeclared", "ARG on line {{line}}", { line: decl.line })
        : t("dockerfileCompletion.hover.envDeclared", "ENV on line {{line}}", { line: decl.line });
    if (decl.value !== null) rows.push([decl.kind === "ARG" ? t("dockerfileCompletion.hover.default", "Default") : t("dockerfileCompletion.hover.value", "Value"), decl.value || '""']);
    else note = t("dockerfileCompletion.hover.noDefault", "No default: it's empty unless the build passes --build-arg {{name}}=…", { name });
  } else if (predefined) {
    text = predefined.about();
    if (!onFrom && DECLARE_FIRST.has(name)) note = t("dockerfileCompletion.hover.declareFirst", "BuildKit sets it, but this stage needs ARG {{name}} before it can use it.", { name });
  } else {
    text = t("dockerfileCompletion.hover.undeclared", "Not declared above this line. The base image may set it; otherwise it's empty.");
  }
  const dom = card(`$${name}`, text, rows, note);
  return { pos: line.from + found.from, end: line.from + found.to, above: true, create: () => ({ dom }) };
});
