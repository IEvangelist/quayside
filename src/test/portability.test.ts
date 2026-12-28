import { describe, expect, it } from "vitest";
import type { EngineInfo } from "../lib/api";
import { blockersOn, detectedKey, detectedOf, namesList, type EnginePortability, type PortabilityReport } from "../lib/portability";
import { countsText, fixesOn, statusLamp, statusWord } from "../lib/portabilityView";

const engine = (kind: EngineInfo["kind"], state: EngineInfo["state"], capabilities: EngineInfo["capabilities"]): EngineInfo => ({ kind, displayName: kind, state, executable: null, capabilities });

describe("what the window tells the check", () => {
  it("passes on only ready engines and the capabilities a fact follows", () => {
    const detected = detectedOf([
      engine("podman", { kind: "ready", version: "5.8.11" }, [
        { feature: "containers.limits", support: "unsupported", reason: "This Podman machine runs rootless." },
        { feature: "containers.pause", support: "available" },
      ]),
      engine("docker", { kind: "ready", version: "29.10.2" }, [{ feature: "builds.secrets", support: "available" }]),
      engine("wslc", { kind: "stopped", version: "3.1.0", machine: "wsl" }, [{ feature: "builds.platforms", support: "unsupported", reason: "No --platform." }]),
    ]);
    expect(detected).toEqual([
      { kind: "docker", capabilities: [{ feature: "builds.secrets", support: "available" }] },
      { kind: "podman", capabilities: [{ feature: "containers.limits", support: "unsupported", reason: "This Podman machine runs rootless." }] },
    ]);
    expect(detectedKey(detected)).toBe("docker:builds.secrets=available;podman:containers.limits=unsupported");
    expect(detectedKey([])).toBe("");
  });
});

const counts = (blockers: number, issues: number, unchecked: number, notes: number) => ({ blockers, issues, unchecked, notes });

describe("an engine's verdict in words", () => {
  it("says the worst it found, as a chip does, and every count for its tooltip", () => {
    expect(statusWord({ status: "blockers", counts: counts(2, 1, 0, 0) })).toBe("2 blockers");
    expect(statusWord({ status: "issues", counts: counts(0, 1, 3, 0) })).toBe("1 issue");
    expect(statusWord({ status: "unchecked", counts: counts(0, 0, 3, 1) })).toBe("3 not checked");
    expect(statusWord({ status: "ready", counts: counts(0, 0, 0, 2) })).toBe("ready");
    expect(countsText(counts(1, 2, 0, 1))).toBe("1 blocker, 2 issues and 1 note");
    expect(countsText(counts(0, 0, 1, 0))).toBe("1 not checked");
    expect(countsText(counts(0, 0, 0, 0))).toBe("Nothing to change");
  });

  it("draws a lamp with a shape and a word for every status", () => {
    expect(statusLamp({ status: "blockers", counts: counts(1, 0, 0, 0) })).toMatchObject({ tone: "danger", label: "1 blocker" });
    expect(statusLamp({ status: "ready", counts: counts(0, 0, 0, 3) })).toMatchObject({ tone: "ok", label: "Ready" });
    expect(statusLamp({ status: "unchecked", counts: counts(0, 0, 2, 0) })).toMatchObject({ tone: "idle", label: "2 not checked" });
  });
});

const finding = (key: string, verdict: "blocker" | "issue", fixes?: string[]) => ({ key, verdict, services: ["worker"], title: `${key} title`, detail: "Why.", fix: "Fix it.", ...(fixes ? { fixes } : {}) });
const on = (kind: EngineInfo["kind"], findings: ReturnType<typeof finding>[]): EnginePortability => ({ engine: kind, here: true, status: findings.length ? "blockers" : "ready", counts: counts(findings.length, 0, 0, 0), findings });
const report = (name: string, engines: EnginePortability[]): PortabilityReport => ({ kind: "app", name, file: `C:\\src\\${name}\\compose.yaml`, engines, rows: [], checked: 29, tookUs: 400 });

describe("asking first", () => {
  it("lists each app's blockers on the engine asked about, and nothing else", () => {
    const shop = report("shop", [on("wslc", [finding("init", "blocker", ["remove:worker:init"]), finding("restart", "issue")]), on("docker", [])]);
    const blog = report("blog", [on("wslc", []), on("docker", [])]);
    expect(blockersOn([shop, blog], "wslc")).toEqual([{ name: "shop", findings: [finding("init", "blocker", ["remove:worker:init"])] }]);
    expect(blockersOn([shop, blog], "docker")).toEqual([]);
    expect(blockersOn([shop], "apple"), "an engine the report doesn't have blocks nothing").toEqual([]);
  });

  it("gathers an engine's fixes once each, for Make All Changes", () => {
    const e = on("wslc", [finding("init", "blocker", ["remove:worker:init"]), finding("ports", "blocker", ["loopback:web", "loopback:api"]), finding("again", "blocker", ["loopback:web"])]);
    expect(fixesOn(e)).toEqual(["remove:worker:init", "loopback:web", "loopback:api"]);
    expect(fixesOn(undefined)).toEqual([]);
  });

  it("names apps the way a sentence does", () => {
    expect(namesList(["shop"])).toBe("shop");
    expect(namesList(["shop", "blog"])).toBe("shop and blog");
    expect(namesList(["shop", "blog", "api"])).toBe("shop, blog and api");
  });
});
