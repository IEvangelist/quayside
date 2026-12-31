import { ensureSyntaxTree, foldable } from "@codemirror/language";
import { EditorState } from "@codemirror/state";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { lineDiff } from "../components/dockerfileEditor/diff";
import { dockerfile } from "../components/dockerfileEditor/language";
import { foldsOf, formatDockerfile, scanDockerfile, skipCheck } from "../components/dockerfileEditor/structure";
import { clampPanel, PANEL_LAYOUT_KEY, readPanelLayout, rememberPanelLayout } from "../components/dockerfileEditor/panelLayout";
import { dropBuffer, keepBuffer, MAX_BUFFERS, readBuffer, unsavedDockerfiles, type DockerfileBuffer } from "../lib/dockerfileEditor";
import { fromFile, textChecker, toFile } from "../lib/dockerfileEditorCalls";
import savedPanel from "./fixtures/v0.14.1/dockerfile-editor-panel.json";

/** Each token of a Dockerfile as [kind, text], blanks left out. */
function tokens(doc: string): [string, string][] {
  const state = EditorState.create({ doc, extensions: [dockerfile()] });
  const tree = ensureSyntaxTree(state, state.doc.length, 5_000)!;
  const out: [string, string][] = [];
  tree.iterate({
    enter: (node) => {
      if (node.type.isTop) return;
      const text = state.sliceDoc(node.from, node.to);
      if (text.trim()) out.push([node.name, text]);
    },
  });
  return out;
}

const kinds = (doc: string, kind: string) => tokens(doc).filter(([k]) => k === kind).map(([, t]) => t);

describe("the Dockerfile language", () => {
  it("reads directives only at the top, and the escape directive's continuations", () => {
    expect(tokens("# syntax=docker/dockerfile:1\nFROM alpine\n").slice(0, 3)).toEqual([
      ["directive", "# syntax"],
      ["operator", "="],
      ["directiveValue", "docker/dockerfile:1"],
    ]);
    expect(kinds("# hello\n# escape=`\nFROM scratch\n", "directive")).toEqual([]);
    const windows = "# escape=`\nFROM mcr.microsoft.com/windows/nanoserver\nRUN dir `\n  C:\\\nUSER app\n";
    expect(kinds(windows, "instruction")).toEqual(["FROM", "RUN", "USER"]);
    expect(kinds(windows, "escape")).toEqual(["`"]);
  });

  it("finds instructions in any case, and only where an instruction starts", () => {
    const doc = "from node:22\nrun apt-get update && \\\n    # a comment in the middle\n\n    apt-get install -y git\nCmd [\"node\", \"app.js\"]\nRUNN x\n";
    expect(kinds(doc, "instruction")).toEqual(["from", "run", "Cmd"]);
    expect(kinds(doc, "comment")).toEqual(["    # a comment in the middle"]);
    expect(kinds(doc, "escape")).toEqual(["\\"]);
  });

  it("splits FROM into flags, the image's name, tag and digest, and the stage", () => {
    expect(tokens("FROM --platform=$BUILDPLATFORM node:22-alpine@sha256:abc123 AS build\n").slice(1)).toEqual([
      ["flag", "--platform"],
      ["operator", "="],
      ["variableName", "$BUILDPLATFORM"],
      ["image", "node"],
      ["imageTag", ":22-alpine"],
      ["digest", "@sha256:abc123"],
      ["keyword", "AS"],
      ["stage", "build"],
    ]);
    expect(kinds("FROM localhost:5000/team/app:1.0\n", "image")).toEqual(["localhost:5000/team/app"]);
    expect(tokens("FROM node:${NODE_VERSION}-${DEBIAN}\n").slice(1)).toEqual([
      ["image", "node"],
      ["imageTag", ":"],
      ["variableName", "${NODE_VERSION}"],
      ["imageTag", "-"],
      ["variableName", "${DEBIAN}"],
    ]);
  });

  it("knows stages by name where FROM and --from use them", () => {
    const doc = "FROM node:22 AS deps\nFROM deps AS build\nCOPY --from=build /app /app\nCOPY --from=nginx:1 /etc/nginx /etc/nginx\n";
    expect(kinds(doc, "stage")).toEqual(["deps", "deps", "build", "build"]);
    expect(kinds(doc, "flagValue")).toEqual(["nginx:1"]);
  });

  it("colors variables, strings, exec form and name=value pairs", () => {
    expect(kinds("RUN echo ${NAME:-x} $HOME \\$NOT \"a $b\" '$c'\n", "variableName")).toEqual(["${NAME:-x}", "$HOME"]);
    expect(kinds("RUN echo \"two words\" 'single'\n", "string")).toEqual(['"two words"', "'single'"]);
    expect(tokens('CMD ["npm", "start"]\n').slice(1)).toEqual([
      ["bracket", "["],
      ["string", '"npm"'],
      ["bracket", ","],
      ["string", '"start"'],
      ["bracket", "]"],
    ]);
    expect(kinds('ENV A=1 B="two words"\nARG VERSION\nLABEL "org.title"=shop\n', "key")).toEqual(["A", "B", "VERSION", '"org.title"']);
    expect(tokens("ENV PATH /usr/local/bin:$PATH\n").slice(1)).toEqual([
      ["key", "PATH"],
      ["variableName", "$PATH"],
    ]);
    expect(tokens("EXPOSE 3000/tcp 8080\n").slice(1)).toEqual([
      ["number", "3000"],
      ["keyword", "/tcp"],
      ["number", "8080"],
    ]);
    expect(kinds("ONBUILD RUN make\nHEALTHCHECK --interval=30s CMD curl -f http://localhost/ || exit 1\n", "instruction")).toEqual(["ONBUILD", "RUN", "HEALTHCHECK"]);
    expect(kinds("HEALTHCHECK --interval=30s CMD curl -f http://localhost/ || exit 1\n", "keyword")).toEqual(["CMD"]);
  });

  it("reads heredocs and their bodies, with variables only when the delimiter isn't quoted", () => {
    const doc = "FROM alpine\nRUN <<EOF\necho $HOME\nEOF\nCOPY <<-'CONF' /etc/app.conf\n\tport=$PORT\n\tCONF\nUSER app\n";
    const all = tokens(doc);
    expect(all.filter(([k]) => k === "heredoc").map(([, t]) => t)).toEqual(["<<EOF", "EOF", "<<-'CONF'", "\tCONF"]);
    expect(kinds(doc, "variableName")).toEqual(["$HOME"]);
    expect(kinds(doc, "heredocBody")).toEqual(["echo ", "\tport=$PORT"]);
    expect(kinds(doc, "instruction")).toEqual(["FROM", "RUN", "COPY", "USER"]);
  });
});

describe("the Dockerfile's structure", () => {
  const MULTI = ["# syntax=docker/dockerfile:1", "ARG V=22", "FROM node:${V} AS build", "RUN <<EOF", "npm ci", "npm run build", "EOF", "", "# the runtime", "FROM nginx", "COPY --from=build /app/dist \\", "     /usr/share/nginx/html", "RUN apt-get update && \\", "  apt-get install -y curl && \\", "  rm -rf /var/lib/apt/lists/*", ""];

  it("folds each stage, each heredoc and each long instruction", () => {
    const s = scanDockerfile(MULTI);
    expect(s.stages).toEqual([
      { line: 3, endLine: 7 },
      { line: 10, endLine: 15 },
    ]);
    expect(s.heredocs).toEqual([{ line: 4, endLine: 7 }]);
    expect([...foldsOf(s)]).toEqual([
      [13, 15],
      [4, 7],
      [3, 7],
      [10, 15],
    ]);
    const state = EditorState.create({ doc: MULTI.join("\n"), extensions: [dockerfile()] });
    const line = (n: number) => state.doc.line(n);
    expect(foldable(state, line(3).from, line(3).to)).toEqual({ from: line(3).to, to: line(7).to });
    expect(foldable(state, line(4).from, line(4).to)).toEqual({ from: line(4).to, to: line(7).to });
    expect(foldable(state, line(11).from, line(11).to)).toBeNull();
  });

  it("formats keywords, trailing spaces, continuations and the end, and leaves heredocs alone", () => {
    const messy = "from node:22 as build  \nrun apt-get update && \\\n  apt-get install -y git && \\\n        rm -rf /var/lib/apt/lists/*\nrun <<EOF\necho keep   \n   indented\nEOF\nonbuild run make\nhealthcheck --interval=5s cmd curl -f http://localhost/\n\n\n";
    expect(formatDockerfile(messy)).toBe(
      "FROM node:22 AS build\nRUN apt-get update && \\\n  apt-get install -y git && \\\n  rm -rf /var/lib/apt/lists/*\nRUN <<EOF\necho keep   \n   indented\nEOF\nONBUILD RUN make\nHEALTHCHECK --interval=5s CMD curl -f http://localhost/\n",
    );
    expect(formatDockerfile("FROM alpine\nRUN a && \\\nb")).toBe("FROM alpine\nRUN a && \\\n    b\n");
    expect(formatDockerfile("FROM alpine\nRUN echo as is")).toBe("FROM alpine\nRUN echo as is\n");
    expect(formatDockerfile("")).toBe("");
  });

  it("skips a BuildKit check in the file's check directive", () => {
    expect(skipCheck("# syntax=docker/dockerfile:1\nFROM alpine\n", "JSONArgsRecommended")).toBe("# syntax=docker/dockerfile:1\n# check=skip=JSONArgsRecommended\nFROM alpine\n");
    expect(skipCheck("# check=skip=StageNameCasing\nFROM alpine\n", "JSONArgsRecommended")).toBe("# check=skip=StageNameCasing,JSONArgsRecommended\nFROM alpine\n");
    expect(skipCheck("# check=error=true\nFROM alpine\n", "JSONArgsRecommended")).toBe("# check=skip=JSONArgsRecommended;error=true\nFROM alpine\n");
    expect(skipCheck("# a comment first\nFROM alpine\n", "X")).toBe("# check=skip=X\n# a comment first\nFROM alpine\n");
    for (const text of ["# check=skip=jsonargsrecommended\nFROM a\n", "# check=skip=all\nFROM a\n"]) expect(skipCheck(text, "JSONArgsRecommended")).toBe(text);
  });
});

describe("Compare's line diff", () => {
  it("lines up changes with three lines around them", () => {
    const before = Array.from({ length: 12 }, (_, i) => `line ${i + 1}`).join("\n");
    const after = before.replace("line 2", "line two").replace("line 11\n", "");
    expect(lineDiff(before, after).map((l) => `${l.kind} ${l.old ?? "-"} ${l.new ?? "-"} ${l.text}`)).toEqual([
      "context 1 1 line 1",
      "remove 2 - line 2",
      "add - 2 line two",
      "context 3 3 line 3",
      "context 4 4 line 4",
      "context 5 5 line 5",
      "gap - - ",
      "context 8 8 line 8",
      "context 9 9 line 9",
      "context 10 10 line 10",
      "remove 11 - line 11",
      "context 12 11 line 12",
    ]);
    expect(lineDiff("a\nb\n", "a\nb\n")).toEqual([]);
    expect(lineDiff("", "FROM alpine\n").map((l) => l.kind)).toEqual(["add"]);
  });
});

describe("the editor's text and the file's", () => {
  it("keeps a file's line breaks, byte order mark and final line break", () => {
    const raw = "\uFEFFFROM alpine\r\nRUN echo hi\r\n";
    const { text, format } = fromFile(raw);
    expect(text).toBe("FROM alpine\nRUN echo hi\n");
    expect(format).toEqual({ crlf: true, bom: true, finalNewline: true });
    expect(toFile(text, format)).toBe(raw);
    expect(toFile("FROM alpine\nRUN echo bye", format)).toBe("\uFEFFFROM alpine\r\nRUN echo bye\r\n");
    const bare = fromFile("FROM alpine\nRUN x");
    expect(toFile(bare.text, bare.format)).toBe("FROM alpine\nRUN x");
  });
});

describe("unsaved text", () => {
  const buffer = (path: string, text: string, saved = text, at = Date.now()): DockerfileBuffer => ({ path, text, saved: { text: saved, fingerprint: "f" }, format: { crlf: false, bom: false, finalNewline: true }, at });
  afterEach(() => {
    for (let i = 0; i < 30; i++) dropBuffer(`C:\\src\\app${i}\\Dockerfile`);
  });

  it("marks a file unsaved while its text differs from what was saved", () => {
    keepBuffer(buffer("C:\\src\\app0\\Dockerfile", "FROM a\n"));
    expect(unsavedDockerfiles().size).toBe(0);
    const before = unsavedDockerfiles();
    keepBuffer(buffer("C:\\src\\app0\\Dockerfile", "FROM b\n", "FROM a\n"));
    expect([...unsavedDockerfiles()]).toEqual(["C:\\src\\app0\\Dockerfile"]);
    expect(unsavedDockerfiles()).not.toBe(before);
    const same = unsavedDockerfiles();
    keepBuffer(buffer("C:\\src\\app0\\Dockerfile", "FROM bc\n", "FROM a\n"));
    expect(unsavedDockerfiles()).toBe(same);
  });

  it("keeps the 20 used last, dropping saved files before unsaved ones", () => {
    keepBuffer(buffer("C:\\src\\app0\\Dockerfile", "FROM b\n", "FROM a\n", 1));
    for (let i = 1; i <= MAX_BUFFERS; i++) keepBuffer(buffer(`C:\\src\\app${i}\\Dockerfile`, "FROM a\n", "FROM a\n", 1 + i));
    expect(readBuffer("C:\\src\\app0\\Dockerfile")).toBeDefined();
    expect(readBuffer("C:\\src\\app1\\Dockerfile")).toBeUndefined();
    expect(readBuffer(`C:\\src\\app${MAX_BUFFERS}\\Dockerfile`)).toBeDefined();
  });
});

describe("checks as you type", () => {
  beforeEach(() => void vi.useFakeTimers());
  afterEach(() => void vi.useRealTimers());

  it("checks once typing pauses, one check at a time, and drops a check of text that changed", async () => {
    let text = "FROM a";
    const resolvers: (() => void)[] = [];
    const run = vi.fn((t: string) => new Promise<string>((resolve) => resolvers.push(() => resolve(t))));
    const apply = vi.fn();
    const checker = textChecker({ text: () => text, run, apply });
    for (const next of ["FROM ab", "FROM abc", "FROM abcd"]) {
      text = next;
      checker.changed();
      await vi.advanceTimersByTimeAsync(100);
    }
    expect(run).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(300);
    expect(run).toHaveBeenCalledTimes(1);
    expect(run).toHaveBeenLastCalledWith("FROM abcd");
    text = "FROM abcde";
    checker.changed();
    await vi.advanceTimersByTimeAsync(300);
    expect(run).toHaveBeenCalledTimes(1);
    resolvers.shift()!();
    await vi.advanceTimersByTimeAsync(0);
    expect(apply).not.toHaveBeenCalled();
    expect(run).toHaveBeenCalledTimes(2);
    expect(run).toHaveBeenLastCalledWith("FROM abcde");
    resolvers.shift()!();
    await vi.advanceTimersByTimeAsync(0);
    expect(apply).toHaveBeenCalledWith("FROM abcde", "FROM abcde");
    checker.dispose();
    checker.changed();
    await vi.advanceTimersByTimeAsync(1_000);
    expect(run).toHaveBeenCalledTimes(2);
  });
});

describe("the bottom panel's layout", () => {
  const store = new Map<string, string>();
  beforeEach(() => {
    store.clear();
    vi.stubGlobal("localStorage", { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => void store.set(k, v), removeItem: (k: string) => void store.delete(k) });
  });
  afterEach(() => vi.unstubAllGlobals());

  it("reads the layout 0.14.1 saved, and keeps what it's given", () => {
    store.set(PANEL_LAYOUT_KEY, JSON.stringify(savedPanel));
    expect(readPanelLayout()).toEqual({ open: false, height: 312 });
    rememberPanelLayout({ open: true, height: 240.6 });
    expect(readPanelLayout()).toEqual({ open: true, height: 241 });
  });

  it("keeps a folded or opened panel the page sizes itself without a height", () => {
    rememberPanelLayout({ open: false });
    expect(store.get(PANEL_LAYOUT_KEY)).toBe('{"open":false}');
    expect(readPanelLayout()).toEqual({ open: false });
    // A height that doesn't read leaves the page to size the panel, and keeps whether it was open.
    store.set(PANEL_LAYOUT_KEY, '{"open":true,"height":-4}');
    expect(readPanelLayout()).toEqual({ open: true });
  });

  it("opens by default when nothing was saved or what was saved doesn't read", () => {
    expect(readPanelLayout()).toBeNull();
    for (const bad of ["{", "null", '{"open":"yes","height":200}', '{"height":200}']) {
      store.set(PANEL_LAYOUT_KEY, bad);
      expect(readPanelLayout(), bad).toBeNull();
    }
  });

  it("keeps the panel between its shortest and the room the editor leaves", () => {
    expect(clampPanel(500, 120, 300)).toBe(300);
    expect(clampPanel(40, 120, 300)).toBe(120);
    expect(clampPanel(200, 120, 80)).toBe(120);
  });
});