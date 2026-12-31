import { beforeEach, describe, expect, it, vi } from "vitest";
import cases from "../../src-tauri/tests/fixtures/dockerfile-names/cases.json";
import { folderChoices, folderName, isFullPath, lastFolder, nameProblem, NEW_DOCKERFILE_KEY, rememberFolder, suffixOf, suggestName } from "../lib/dockerfileStarters";
import saved from "./fixtures/v0.14.1/new-dockerfile.json";

const store = new Map<string, string>();
vi.stubGlobal("localStorage", { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => void store.set(k, v), removeItem: (k: string) => void store.delete(k) });

beforeEach(() => store.clear());

describe("New Dockerfile", () => {
  // src-tauri/src/craft/starters.rs holds names to the same cases, so the window and the backend agree.
  it("names a Dockerfile as the backend does", () => {
    for (const name of cases.valid) expect(nameProblem(name), name).toBeNull();
    for (const [why, names] of Object.entries(cases.invalid)) {
      for (const name of names) expect(nameProblem(name), `${JSON.stringify(name)} (${why})`).toBe(why);
    }
    expect(nameProblem(`Dockerfile.${"a".repeat(128)}`)).toBe("characters");
  });

  it("says a name the folder has is taken, whatever its case", () => {
    expect(nameProblem("dockerfile", ["Dockerfile"])).toBe("exists");
    expect(nameProblem("Dockerfile.dev", ["Dockerfile"])).toBeNull();
  });

  it("suggests Dockerfile, then one named after the starter, numbered past those taken", () => {
    expect(suggestName([], "node")).toBe("Dockerfile");
    expect(suggestName(["Containerfile"], "node")).toBe("Dockerfile");
    expect(suggestName(["dockerfile"], "node")).toBe("Dockerfile.node");
    expect(suggestName(["Dockerfile", "Dockerfile.node", "dockerfile.node-2"], "node")).toBe("Dockerfile.node-3");
    expect(suffixOf({ id: "detected", stack: "python" })).toBe("python");
    expect(suffixOf({ id: "multistage", stack: null })).toBe("multistage");
    expect(suffixOf({ id: "empty", stack: null })).toBe("new");
  });

  it("offers the last folder, then recent Dockerfiles' folders, each once", () => {
    const recent = [{ context: "C:\\src\\api\\" }, { context: "c:\\src\\catalog" }, { context: "C:\\src\\api" }, { context: "/home/ana/web" }, { context: "/srv/one" }];
    expect(folderChoices("C:\\src\\catalog", recent)).toEqual(["C:\\src\\catalog", "C:\\src\\api", "/home/ana/web", "/srv/one"]);
    expect(folderChoices(null, recent, 2)).toEqual(["C:\\src\\api", "c:\\src\\catalog"]);
    expect(folderChoices(null, [])).toEqual([]);
  });

  it("reads only full paths, and names a folder by its last part", () => {
    for (const path of ["C:\\src\\app", "c:/src", "\\\\server\\share", "/home/ana"]) expect(isFullPath(path), path).toBe(true);
    for (const path of ["", "src\\app", "C:", "~/app", "\\\\"]) expect(isFullPath(path), path).toBe(false);
    expect(folderName("C:\\src\\catalog\\")).toBe("catalog");
    expect(folderName("/home/ana/web")).toBe("web");
  });

  it("keeps the folder 0.14.1 created a Dockerfile in, and drops what isn't one", () => {
    store.set(NEW_DOCKERFILE_KEY, JSON.stringify(saved));
    expect(lastFolder()).toBe("C:\\src\\catalog");
    for (const bad of ['{"folder":""}', '{"folder":3}', '["C:\\\\src"]', "not json"]) {
      store.set(NEW_DOCKERFILE_KEY, bad);
      expect(lastFolder(), bad).toBeNull();
    }
    rememberFolder("/home/ana/web");
    expect(JSON.parse(store.get(NEW_DOCKERFILE_KEY)!)).toEqual({ folder: "/home/ana/web" });
    expect(lastFolder()).toBe("/home/ana/web");
  });
});
