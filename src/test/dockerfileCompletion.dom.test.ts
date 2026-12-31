// @vitest-environment jsdom
import { acceptCompletion, completionStatus, currentCompletions, startCompletion } from "@codemirror/autocomplete";
import { EditorSelection, EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { HubTag, Image, ScanReport } from "../lib/api";

const invoke = vi.fn(async (_cmd: string, _args?: Record<string, unknown>): Promise<unknown> => null);
vi.mock("@tauri-apps/api/core", () => ({ invoke: (cmd: string, args?: Record<string, unknown>) => invoke(cmd, args) }));

const { dockerfileCompletion, loadCompletion } = await import("../lib/dockerfileCompletion");
await loadCompletion();
const { imageCard } = await import("../lib/dockerfileCompletion/hover");
const { info } = await import("../lib/dockerfileCompletion/ui");
const { clearSuggestCache } = await import("../lib/imageSuggest");
const { clearPathCache } = await import("../lib/dockerfileCompletion/paths");
const { queryClient } = await import("../lib/queryClient");
const { PREFERENCES_KEY } = await import("../lib/preferences");

const image = (repository: string, tag: string): Image => ({ id: `${repository}:${tag}`, repository, tag, sizeBytes: 180_000_000, createdAt: 1_790_000_000, containers: 0 });
const hubTag = (name: string, updated: string, platforms = ["linux/amd64", "linux/arm64"]): HubTag => ({ name, updated, sizeBytes: 52_000_000, platforms });

// jsdom lays nothing out; CodeMirror measures text through ranges, so give them empty boxes.
Range.prototype.getClientRects = function () {
  return Object.assign([], { item: () => null }) as unknown as DOMRectList;
};
Range.prototype.getBoundingClientRect = () => new DOMRect();

let view: EditorView | null = null;

/** An editor with completion, the cursor where `|` is. */
function editor(doc: string) {
  const pos = doc.indexOf("|");
  view = new EditorView({
    parent: document.body,
    state: EditorState.create({
      doc: doc.slice(0, pos) + doc.slice(pos + 1),
      selection: { anchor: pos },
      extensions: [dockerfileCompletion({ engine: () => "docker", context: () => "/src/shop" })],
    }),
  });
  view.focus();
  return view;
}

/** Types as a person does, so completion opens on its own. */
function type(v: EditorView, text: string) {
  for (const ch of text) {
    const at = v.state.selection.main.head;
    v.dispatch({ changes: { from: at, insert: ch }, selection: EditorSelection.cursor(at + 1), userEvent: "input.type" });
  }
}

const shown = (v: EditorView) => currentCompletions(v.state).map((c) => c.label);

async function settled(v: EditorView) {
  await vi.waitFor(() => expect(completionStatus(v.state)).toBe("active"), { timeout: 3_000 });
  // Let the list take keys: CodeMirror ignores them for 75 ms after it opens.
  await new Promise((r) => setTimeout(r, 90));
}

beforeEach(() => {
  queryClient.clear();
  clearSuggestCache();
  clearPathCache();
  localStorage.clear();
  invoke.mockReset();
  queryClient.setQueryData(["docker", "images"], [image("node", "22-alpine"), image("contoso/api", "1.4")]);
  queryClient.setQueryData(["docker", "registries"], [{ engine: "docker", server: "contoso.azurecr.io", username: "00000000", source: "az" }]);
  invoke.mockImplementation(async (cmd) => {
    switch (cmd) {
      case "image_search":
        return [{ name: "nginxinc/nginx-unprivileged", description: "Unprivileged NGINX", stars: 164, pulls: 1_200_000_000, official: false }];
      case "image_tags":
        return [hubTag("latest", "2026-12-20T00:00:00Z"), hubTag("22", "2026-12-19T00:00:00Z"), hubTag("22-alpine", "2026-12-18T00:00:00Z"), hubTag("20", "2026-11-01T00:00:00Z")];
      case "craft_context_paths":
        return { entries: [{ name: "src", dir: true, ignored: false }, { name: "package.json", dir: false, ignored: false }], truncated: false };
      default:
        return null;
    }
  });
});

afterEach(() => {
  view?.destroy();
  view = null;
});

describe("completion in an editor", () => {
  it("lists stages, then the engine's images, then official ones, and inserts the one chosen", async () => {
    const v = editor("FROM node:22 AS deps\nFROM |");
    startCompletion(v);
    await settled(v);
    const labels = shown(v);
    expect(labels[0]).toBe("deps");
    expect(labels.indexOf("contoso/api")).toBeLessThan(labels.indexOf("alpine"));
    expect(document.querySelector(".cm-tooltip-autocomplete [role=listbox]")?.getAttribute("aria-label")).toBe("Completions");
    expect(document.querySelectorAll(".cm-tooltip-autocomplete li").length).toBe(labels.length);
    expect(acceptCompletion(v)).toBe(true);
    expect(v.state.doc.toString()).toBe("FROM node:22 AS deps\nFROM deps");
  });

  it("opens on typing, narrows as you type, and opens again for an image after FROM", async () => {
    const v = editor("|");
    type(v, "FR");
    await settled(v);
    // In an empty file the multi-stage build comes first.
    expect(currentCompletions(v.state)[0].displayLabel).toBe("FROM … AS build");
    v.dispatch({ effects: [] });
    const keyword = currentCompletions(v.state).findIndex((c) => c.label === "FROM" && c.type === "keyword");
    for (let i = 0; i < keyword; i++) v.contentDOM.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
    expect(acceptCompletion(v)).toBe(true);
    expect(v.state.doc.toString()).toBe("FROM ");
    await settled(v);
    expect(shown(v)).toContain("node");
  });

  it("takes the suggestion when Enter comes right after a keystroke", async () => {
    const v = editor("FROM node AS build\nFROM alpine\n|");
    type(v, "COPY --");
    await settled(v);
    type(v, "fr");
    // No other source is being asked, so the list stays usable and Enter takes --from= at once.
    expect(completionStatus(v.state)).toBe("active");
    expect(acceptCompletion(v)).toBe(true);
    expect(v.state.doc.line(3).text).toBe("COPY --from=");
    await settled(v);
    expect(shown(v)[0]).toBe("build");
    type(v, "b");
    expect(acceptCompletion(v)).toBe(true);
    expect(v.state.doc.line(3).text).toBe("COPY --from=build");
  });

  it("adds Docker Hub's answers after the local ones, without repeating them", async () => {
    const v = editor("FROM |");
    type(v, "ngi");
    await vi.waitFor(() => expect(shown(v)).toContain("nginxinc/nginx-unprivileged"), { timeout: 3_000 });
    expect(shown(v).filter((l) => l === "nginx")).toHaveLength(1);
    expect(shown(v).indexOf("nginx")).toBeLessThan(shown(v).indexOf("nginxinc/nginx-unprivileged"));
    expect(invoke).toHaveBeenCalledWith("image_search", { source: "hub", query: "ngi" });
  });

  it("lists tags newest first with when each was pushed, the engine's first", async () => {
    const v = editor("FROM node|");
    type(v, ":");
    await vi.waitFor(() => expect(shown(v)).toContain("20"), { timeout: 3_000 });
    expect(shown(v)).toEqual(["22-alpine", "latest", "22", "20"]);
    expect(currentCompletions(v.state)[0].detail).toBe("On this engine");
    expect(currentCompletions(v.state)[1].detail).toMatch(/·/);
  });

  it("says in the footer when a registry can't be reached", async () => {
    invoke.mockImplementation(async (cmd) => {
      if (cmd === "image_search") throw { code: "command", message: "Couldn't reach Docker Hub.", detail: null };
      return null;
    });
    const v = editor("FROM |");
    type(v, "no");
    await vi.waitFor(() => expect(document.querySelector(".cm-df-notice")?.textContent).toBe("Docker Hub couldn't be reached or refused, so it adds nothing here."), { timeout: 3_000 });
    expect(document.querySelector(".cm-df-notice")?.getAttribute("role")).toBe("status");
    expect(shown(v)).toContain("node");
  });

  it("asks no registry with registry suggestions off", async () => {
    localStorage.setItem(PREFERENCES_KEY, JSON.stringify({ imageSuggestions: false }));
    const v = editor("FROM |");
    type(v, "ngi");
    await settled(v);
    await new Promise((r) => setTimeout(r, 300));
    expect(shown(v)[0]).toBe("nginx");
    expect(shown(v)).not.toContain("nginxinc/nginx-unprivileged");
    expect(invoke).not.toHaveBeenCalledWith("image_search", expect.anything());
  });

  it("completes files in the build folder and opens a folder's list once it's chosen", async () => {
    const v = editor("FROM node\nCOPY |");
    startCompletion(v);
    await settled(v);
    expect(shown(v)).toEqual(["src/", "package.json"]);
    expect(acceptCompletion(v)).toBe(true);
    expect(v.state.doc.toString()).toBe("FROM node\nCOPY src/");
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith("craft_context_paths", { context: "/src/shop", dir: "src" }), { timeout: 3_000 });
  });

  it("turns on in an editor opened before its code loaded, and leaves one closed by then alone", async () => {
    // Fresh modules, so completion's chunk hasn't loaded yet; CodeMirror comes along so it's one copy.
    vi.resetModules();
    const fresh = await import("../lib/dockerfileCompletion");
    const { EditorState: State } = await import("@codemirror/state");
    const { EditorView: View } = await import("@codemirror/view");
    const { startCompletion: start } = await import("@codemirror/autocomplete");
    const open = (doc: string) => new View({ parent: document.body, state: State.create({ doc, extensions: [fresh.dockerfileCompletion({ engine: () => "docker", context: () => null })] }) });
    const early = open("FR");
    const closed = open("FR");
    const dispatch = vi.spyOn(closed, "dispatch");
    closed.destroy();
    expect(start(early)).toBe(false);
    await fresh.loadCompletion();
    await vi.waitFor(() => expect(start(early)).toBe(true));
    expect(dispatch).not.toHaveBeenCalled();
    // Loaded, it's there from the start.
    const later = open("FR");
    expect(start(later)).toBe(true);
    early.destroy();
    later.destroy();
  });
});

describe("what shows beside an option and on hover", () => {
  it("shows an instruction's summary and form, and an image's details", async () => {
    const panel = info({ text: "Starts a build stage", code: "FROM image:tag AS name", rows: [["Pulls", "1.2B"]] });
    expect(panel.querySelector("p")?.textContent).toBe("Starts a build stage");
    expect(panel.querySelector("code")?.textContent).toBe("FROM image:tag AS name");
    expect(panel.querySelector("dd")?.textContent).toBe("1.2B");
  });

  it("shows when an image's tag was pushed, its size, platforms, the engine's copy and the latest scan", async () => {
    queryClient.setQueryData(["docker", "security"], [
      { image: "node:22-alpine", imageId: null, engine: "docker", scanner: "trivy", scannerVersion: null, scannedMs: Date.now() - 86_400_000, summary: { critical: 0, high: 2, medium: 1, low: 0, unknown: 0, fixable: 2 }, vulnerabilities: [], scanners: [] },
    ] satisfies ScanReport[]);
    const card = await imageCard("node:22-alpine", { engine: () => "docker", enabled: () => true });
    const rows = Object.fromEntries([...card.querySelectorAll("dt")].map((dt) => [dt.textContent, dt.nextElementSibling?.textContent]));
    expect(card.querySelector(".cm-df-hover-title")?.textContent).toBe("node:22-alpine");
    expect(card.querySelector("p")?.textContent).toBe("Node.js, on Debian or Alpine");
    expect(rows.Platforms).toBe("linux/amd64 and linux/arm64");
    expect(rows.Size).toBe("52 MB");
    expect(rows["On this engine"]).toBe("180 MB");
    expect(rows["Last scan"]).toMatch(/^2 high and 1 medium, scanned /);
  });

  it("says what turning registry suggestions on would add when it's off", async () => {
    const card = await imageCard("redis:8", { engine: () => "docker", enabled: () => false });
    expect(card.querySelector(".cm-df-info-note")?.textContent).toMatch(/Settings > Builds/);
    expect(invoke).not.toHaveBeenCalledWith("image_tags", expect.anything());
  });
});
