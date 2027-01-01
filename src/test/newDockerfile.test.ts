import { beforeEach, describe, expect, it, vi } from "vitest";
import { lastFolder, NEW_DOCKERFILE_KEY, rememberFolder, splitPath, suggestedPath } from "../lib/newDockerfile";
import saved from "./fixtures/v0.14.1/new-dockerfile.json";

const store = new Map<string, string>();
vi.stubGlobal("localStorage", { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => void store.set(k, v), removeItem: (k: string) => void store.delete(k) });

beforeEach(() => store.clear());

describe("New Dockerfile", () => {
  it("splits the Save dialog's path into the folder and the file's name", () => {
    expect(splitPath("C:\\src\\app\\Dockerfile")).toEqual({ folder: "C:\\src\\app", name: "Dockerfile" });
    expect(splitPath("/home/ana/web/Dockerfile.dev")).toEqual({ folder: "/home/ana/web", name: "Dockerfile.dev" });
    expect(splitPath("C:\\Dockerfile")).toEqual({ folder: "C:\\", name: "Dockerfile" });
    expect(splitPath("/Containerfile")).toEqual({ folder: "/", name: "Containerfile" });
  });

  it("starts the Save dialog at Dockerfile in the last folder, in that folder's separators", () => {
    expect(suggestedPath(null)).toBe("Dockerfile");
    expect(suggestedPath("C:\\src\\catalog\\")).toBe("C:\\src\\catalog\\Dockerfile");
    expect(suggestedPath("/home/ana/web")).toBe("/home/ana/web/Dockerfile");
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
