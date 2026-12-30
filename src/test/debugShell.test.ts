import { describe, expect, it } from "vitest";
import { engineNames } from "../lib/api";
import { BUSYBOX_TOOLS, initialWay, NETSHOOT_TOOLS, toolsOf, worksOnText, type DebugOptions } from "../lib/debugShell";

const options = (toolbox: boolean, copy: boolean, recommended: DebugOptions["recommended"]): DebugOptions => ({
  running: true,
  platform: "linux/amd64",
  ways: [
    toolbox ? { strategy: "toolbox", engines: ["docker", "podman"], support: "available" } : { strategy: "toolbox", engines: ["docker", "podman"], support: "unsupported", reason: "No --pid." },
    copy ? { strategy: "copy", engines: ["wslc", "docker", "podman", "apple"], support: "available" } : { strategy: "copy", engines: ["wslc", "docker", "podman", "apple"], support: "unsupported", reason: "Read-only." },
  ],
  recommended,
  copyBytes: 1_214_736,
  copyDir: "/.quayside-debug",
});

describe("debug shells", () => {
  it("starts on the way Quayside recommends, keeps a choice that still works, and drops one that doesn't", () => {
    expect(initialWay(options(true, true, "toolbox"), null)).toBe("toolbox");
    expect(initialWay(options(true, true, "toolbox"), "copy")).toBe("copy");
    expect(initialWay(options(false, true, "copy"), "toolbox")).toBe("copy");
    expect(initialWay(options(false, false, null), "toolbox")).toBeNull();
    expect(initialWay(undefined, "copy")).toBe("copy");
  });

  it("says which engines a way works on, in one sentence", () => {
    expect(worksOnText(["docker", "podman"], engineNames, 4)).toBe("Works on Docker Engine and Podman.");
    expect(worksOnText(["wslc", "docker", "podman"], engineNames, 4)).toBe("Works on WSL Containers, Docker Engine and Podman.");
    expect(worksOnText(["wslc", "docker", "podman", "apple"], engineNames, 4)).toBe("Works on every Linux engine.");
    expect(worksOnText(["docker"], engineNames, 4)).toBe("Works on Docker Engine.");
    expect(worksOnText([], engineNames, 4)).toBe("Works on no engine.");
  });

  it("lists netshoot's tools for a netshoot toolbox and BusyBox's otherwise", () => {
    expect(toolsOf({ toolbox: "netshoot" })).toBe(NETSHOOT_TOOLS);
    expect(toolsOf({ toolbox: "busybox" })).toBe(BUSYBOX_TOOLS);
    expect(toolsOf({ toolbox: null })).toBe(BUSYBOX_TOOLS);
    const tools = BUSYBOX_TOOLS.flatMap((g) => g.tools);
    expect(new Set(tools).size).toBe(tools.length);
  });
});
