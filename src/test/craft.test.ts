import { beforeEach, describe, expect, it, vi } from "vitest";
import { findingCounts, forgetDockerfile, recentDockerfiles, rememberDockerfile, RECENT_DOCKERFILES_KEY, tokenize, verdictText, vscodeFileLink, workbenchHref, type DockerfileFinding } from "../lib/craft";
import { INSTRUCTIONS } from "../lib/dockerfileDocs";
import recent from "./fixtures/v0.9.0/recent-dockerfiles.json";

const store = new Map<string, string>();
vi.stubGlobal("localStorage", { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => void store.set(k, v), removeItem: (k: string) => void store.delete(k) });

beforeEach(() => store.clear());

const finding = (severity: DockerfileFinding["severity"], line = 1): DockerfileFinding => ({
  id: `r:${line}`,
  rule: "r",
  category: "size",
  severity,
  line,
  endLine: line,
  title: "t",
  detail: "d",
  fix: "f",
  snippet: null,
  dockerCheck: null,
  fixable: false,
});

describe("Dockerfile workbench", () => {
  it("colors keywords, flags, strings, variables and comments", () => {
    expect(tokenize("RUN --mount=type=cache,target=/root/.npm npm ci", true).map((t) => t.kind)).toEqual(["keyword", "text", "flag", "text"]);
    expect(tokenize('ENV A="b c" D=$E', true).filter((t) => t.kind !== "text").map((t) => [t.kind, t.text])).toEqual([
      ["keyword", "ENV"],
      ["string", '"b c"'],
      ["variable", "$E"],
    ]);
    expect(tokenize("    && rm -rf ${DIR}", false).map((t) => t.kind)).toEqual(["text", "variable"]);
    expect(tokenize("  # note", false)).toEqual([{ kind: "comment", text: "  # note" }]);
  });

  it("documents every instruction the checks can point at", () => {
    for (const k of ["FROM", "RUN", "CMD", "ENTRYPOINT", "COPY", "ADD", "ENV", "ARG", "WORKDIR", "USER", "EXPOSE", "VOLUME", "LABEL", "HEALTHCHECK", "SHELL", "STOPSIGNAL", "ONBUILD", "MAINTAINER"]) {
      expect(INSTRUCTIONS[k]?.summary, k).toBeTruthy();
    }
  });

  it("links to the workbench and to VS Code at a line", () => {
    expect(workbenchHref("C:\\a b\\Dockerfile", "C:\\a b")).toBe("/builds/dockerfile?path=C%3A%5Ca+b%5CDockerfile&context=C%3A%5Ca+b");
    expect(workbenchHref("/src/Dockerfile")).toBe("/builds/dockerfile?path=%2Fsrc%2FDockerfile");
    expect(vscodeFileLink("C:\\src\\my app\\Dockerfile", 12)).toBe("vscode://file/C:/src/my%20app/Dockerfile:12");
    expect(vscodeFileLink("/home/ana/Dockerfile")).toBe("vscode://file/home/ana/Dockerfile");
  });

  it("counts findings by severity", () => {
    expect(findingCounts([finding("problem"), finding("warning"), finding("warning"), finding("note")])).toEqual({ problems: 1, warnings: 2, notes: 1 });
  });

  it("remembers recent Dockerfiles newest first, once each, and forgets them", () => {
    rememberDockerfile({ path: "/a/Dockerfile", context: "/a", findings: [finding("problem")] }, 1);
    rememberDockerfile({ path: "/b/Dockerfile", context: "/b", findings: [] }, 2);
    rememberDockerfile({ path: "/a/Dockerfile", context: "/a", findings: [finding("warning")] }, 3);
    expect(recentDockerfiles().map((r) => [r.path, r.problems, r.warnings])).toEqual([
      ["/a/Dockerfile", 0, 1],
      ["/b/Dockerfile", 0, 0],
    ]);
    forgetDockerfile("/a/Dockerfile");
    expect(recentDockerfiles().map((r) => r.path)).toEqual(["/b/Dockerfile"]);
    store.set(RECENT_DOCKERFILES_KEY, JSON.stringify([{ path: 1 }, ...recent]));
    expect(recentDockerfiles()).toEqual(recent);
  });

  it("states the readiness verdict", () => {
    expect(verdictText({ ready: true, failures: 0, warnings: 0, unknown: 0 })).toBe("Ready to publish");
    expect(verdictText({ ready: true, failures: 0, warnings: 2, unknown: 1 })).toBe("Ready to publish (2 warnings, 1 not checked yet)");
    expect(verdictText({ ready: false, failures: 1, warnings: 0, unknown: 0 })).toBe("Fix 1 thing before publishing");
  });
});
