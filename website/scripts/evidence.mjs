// Turns the Evidence column of docs/compatibility.md into the blocks the compatibility drawer lays
// out the same way for every row. Used by sync.mjs.
import { marked } from "marked";

export const toGitHub = (md) => md.replace(/\]\(#/g, "](https://github.com/IEvangelist/quayside/blob/main/docs/compatibility.md#");

const ENGINE_PREFIX = /(?:^|(?<=[.;]\s))(WSL Containers|Docker Engine|Podman|Apple Containers|Windows Containers):\s/g;
const PREFIX_KIND = { "WSL Containers": "wslc", "Docker Engine": "docker", Podman: "podman", "Apple Containers": "apple", "Windows Containers": "windows" };
const CLI_KIND = { wslc: "wslc", wsl: "wslc", docker: "docker", podman: "podman", container: "apple" };

/** Splits on a separator that isn't inside backticks. */
function splitOutsideCode(md, sep) {
  const out = [];
  let cur = "";
  let code = false;
  for (const ch of md) {
    if (ch === "`") code = !code;
    if (ch === sep && !code) {
      out.push(cur);
      cur = "";
    } else cur += ch;
  }
  out.push(cur);
  return out.map((s) => s.trim()).filter(Boolean);
}

const codeSpans = (md) => [...md.matchAll(/`([^`]+)`/g)].map((m) => m[1]);
/** Only code spans and the punctuation or "or" between them: a list of commands, not prose. */
const commandsOnly = (md) => codeSpans(md).length > 0 && md.replace(/`[^`]+`/g, "").replace(/\b(or|and|then)\b|[,;.\s()]/g, "") === "";

/**
 * One block per engine the evidence names (from "Podman: …" prefixes, or from clauses whose commands
 * all start with one engine's CLI), plus one for what applies to every engine. Each block is a list
 * of commands or a note. Live test names are left out; the drawer shows those as their own cards.
 * @param {string} md the Evidence cell's Markdown
 * @param {(name: string) => boolean} isTest whether a code span names a live test
 * @returns {{ engine: string | null, commands: string[], note: string }[]}
 */
export function evidenceBlocks(md, isTest) {
  const stripped = md
    .replace(/`([a-z0-9_]+)`/g, (m, name) => (isTest(name) ? "" : m))
    .replace(/(?:[,;]\s*){2,}/g, ", ")
    .replace(/^[\s,;.]+|[\s,;]+$/g, "");
  if (!stripped.replace(/[\s,;.]/g, "")) return [];
  const parts = [];
  const marks = [...stripped.matchAll(ENGINE_PREFIX)];
  if (marks.length) {
    const lead = stripped.slice(0, marks[0].index).trim();
    if (lead) parts.push({ engine: null, md: lead });
    marks.forEach((m, i) => parts.push({ engine: PREFIX_KIND[m[1]], md: stripped.slice(m.index + m[0].length, marks[i + 1]?.index ?? stripped.length).trim() }));
  } else {
    const clauses = splitOutsideCode(stripped, ";");
    const kinds = clauses.map((c) => {
      if (!commandsOnly(c)) return undefined;
      const found = new Set(codeSpans(c).map((s) => CLI_KIND[s.trim().split(/\s+/)[0]]));
      return found.size === 1 && !found.has(undefined) ? [...found][0] : undefined;
    });
    if (clauses.length > 1 && kinds.every(Boolean)) clauses.forEach((c, i) => parts.push({ engine: kinds[i], md: c }));
    else parts.push({ engine: null, md: stripped });
  }
  return parts
    .map(({ engine, md: text }) => {
      const body = text.replace(/[\s.]+$/, "");
      if (commandsOnly(body)) return { engine, commands: codeSpans(body), note: "" };
      return { engine, commands: [], note: marked.parseInline(toGitHub(body.charAt(0).toUpperCase() + body.slice(1))) };
    })
    .filter((b) => b.commands.length || b.note);
}
