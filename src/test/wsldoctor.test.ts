import { describe, expect, it } from "vitest";
import {
  changeOf,
  diskFacts,
  diskName,
  draftOf,
  dueNow,
  memoryText,
  planSentence,
  possessive,
  readSchedule,
  reclaimedText,
  roleText,
  worthCompacting,
  type DiskPlan,
  type Scheduled,
  type WslDisk,
} from "../lib/wsldoctor";

const GB = 1_000_000_000;
const GIB = 2 ** 30;

const disk = (over: Partial<WslDisk> = {}): WslDisk => ({
  id: "docker:data",
  owner: "docker",
  role: "data",
  label: "Docker Engine",
  distro: "Ubuntu-24.04",
  path: "C:\\Users\\you\\AppData\\Local\\wsl\\{ba83c1}\\quayside-data.vhdx",
  onDiskBytes: 46 * GB,
  lengthBytes: 46 * GB,
  sparse: false,
  running: true,
  usedBytes: 12 * GB,
  limitBytes: 1007 * GB,
  usedAtMs: null,
  reclaimableBytes: 33.1 * GB,
  managed: true,
  compact: { available: true, reason: null },
  makeSparse: { available: false, reason: "Only a distro's own disk can be made sparse. Compact Now shrinks a data disk." },
  manual: [],
  ...over,
});

const plan = (over: Partial<DiskPlan> = {}): DiskPlan => ({
  disk: disk(),
  action: "compact",
  items: [],
  freesBytes: 18 * GB,
  stops: "Docker Engine",
  shutdown: [],
  shutsDown: false,
  admin: true,
  tool: "Optimize-VHD",
  engine: "docker",
  note: null,
  ...over,
});

describe("WSL disks in words", () => {
  it("names each disk the way a sentence needs it", () => {
    expect([possessive("Docker Engine"), possessive("WSL Containers")]).toEqual(["Docker Engine's", "WSL Containers'"]);
    expect(diskName(disk())).toBe("Docker Engine's data disk");
    expect(diskName(disk({ owner: "wslc", role: "session", label: "WSL Containers" }))).toBe("WSL Containers' session disk");
    expect(diskName(disk({ owner: "kubernetes", role: "system", label: "Kubernetes" }))).toBe("Kubernetes' system disk");
    expect(diskName(disk({ owner: "distro", role: "system", label: "Debian" }))).toBe("Debian's disk");
    expect(diskName(disk({ owner: "wslc", role: "session", label: "WSL Containers session wslc-other" }))).toBe("WSL Containers session wslc-other's disk");
    expect([roleText(disk({ owner: "distro", role: "system" })), roleText(disk({ role: "system" })), roleText(disk({ role: "session" }))]).toEqual(["Distro disk", "System disk", "Session disk"]);
  });

  it("says what's used inside and what compacting frees, or why it can't tell", () => {
    const now = Date.UTC(2026, 11, 28, 12);
    expect(diskFacts(disk(), now)).toEqual(["12 GB used inside", "about 33.1 GB to free"]);
    expect(diskFacts(disk({ reclaimableBytes: 0.4 * GB }), now)).toEqual(["12 GB used inside", "little to free"]);
    expect(diskFacts(disk({ running: false, usedAtMs: now - 2 * 3_600_000 }), now)[0]).toBe("12 GB used inside when last read, 2 hours ago");
    const stopped = { usedBytes: null, reclaimableBytes: null, running: false };
    expect(diskFacts(disk({ ...stopped, owner: "podman", label: "Podman", role: "system" }), now)).toEqual(["Start Podman to see what's used inside"]);
    expect(diskFacts(disk({ ...stopped, owner: "distro", label: "Debian", role: "system" }), now)).toEqual(["Start it to see what's used inside"]);
    expect(diskFacts(disk({ ...stopped, running: true }), now)).toEqual(["Couldn't read what's used inside"]);
    // Quayside never looks inside Docker Desktop's disks, running or not.
    expect(diskFacts(disk({ ...stopped, owner: "dockerDesktop", label: "Docker Desktop" }), now)).toEqual(["Quayside doesn't look inside Docker Desktop's disks"]);
  });

  it("calls a disk worth compacting with a gigabyte and a quarter of its file to free", () => {
    expect(worthCompacting({ reclaimableBytes: 13.5 * GB, onDiskBytes: 18.6 * GB })).toBe(true);
    expect(worthCompacting({ reclaimableBytes: 1.2 * GB, onDiskBytes: 9.1 * GB })).toBe(false);
    expect(worthCompacting({ reclaimableBytes: 0.8 * GB, onDiskBytes: 1.2 * GB })).toBe(false);
    expect(worthCompacting({ reclaimableBytes: null, onDiskBytes: 18.6 * GB })).toBe(false);
  });

  it("leads the preview with what it frees and everything that stops", () => {
    expect(planSentence(plan())).toBe("Frees about 18 GB. Docker Engine stops while it runs.");
    expect(planSentence(plan({ freesBytes: 0.3 * GB }))).toBe("Frees what WSL can give back. Docker Engine stops while it runs.");
    const shutdown = [
      { name: "quayside-k3s", restarts: true },
      { name: "Alpine", restarts: false },
    ];
    expect(planSentence(plan({ freesBytes: 1.2 * GB, shutsDown: true, shutdown }))).toBe(
      "Frees about 1.2 GB. Docker Engine stops, and WSL shuts down while it runs, so quayside-k3s and Alpine stop too.",
    );
    expect(planSentence(plan({ action: "sparse", stops: null, freesBytes: null, shutsDown: true, shutdown: [{ name: "Ubuntu-24.04", restarts: true }] }))).toBe(
      "Gives space back on its own from now on. WSL shuts down while it runs, so Ubuntu-24.04 stops too.",
    );
    expect(planSentence(plan({ stops: null, shutsDown: true }))).toBe("Frees about 18 GB. WSL shuts down while it runs.");
    expect(planSentence(plan({ stops: null }))).toBe("Frees about 18 GB. Nothing stops.");
  });
});

describe("WSL memory in words", () => {
  it("writes memory as Windows and .wslconfig count it", () => {
    expect([memoryText(16 * GIB), memoryText(7.9 * GIB), memoryText(41 * 2 ** 20), memoryText(150.4 * GIB)]).toEqual(["16 GB", "7.9 GB", "41 MB", "150 GB"]);
    expect(reclaimedText({ beforeBytes: 7.9 * GIB, afterBytes: 3.8 * GIB })).toBe("It held 7.9 GB and holds 3.8 GB now.");
    expect(reclaimedText({ beforeBytes: 2 * GIB, afterBytes: 1.98 * GIB })).toBe("It held 2 GB, as little as it could already.");
    expect(reclaimedText({ beforeBytes: null, afterBytes: null })).toBe("WSL gives the memory back over the next few seconds.");
  });

  it("turns the .wslconfig rows into a change, and nothing when they match the file", () => {
    const saved = draftOf({ memoryBytes: 12 * GIB, reclaim: "dropCache", reclaimSet: false });
    expect(saved).toEqual({ memoryGb: 12, reclaim: null });
    expect(changeOf(saved, saved)).toEqual({});
    expect(changeOf(saved, { memoryGb: 16, reclaim: null })).toEqual({ memoryBytes: 16 * GIB });
    expect(changeOf(saved, { memoryGb: 0, reclaim: "gradual" })).toEqual({ memoryBytes: 0, reclaim: "gradual" });
    expect(changeOf({ memoryGb: 0, reclaim: "disabled" }, { memoryGb: 0, reclaim: null })).toEqual({ reclaim: "default" });
  });
});

describe("Compact When Idle", () => {
  const schedule: Record<string, Scheduled> = {
    "wslc:wslc-cli-you": { engine: "wslc", name: "WSL Containers' session disk", scheduledAt: 1 },
    "docker:data": { engine: "docker", name: "Docker Engine's data disk", scheduledAt: 2 },
  };

  it("keeps what it can read of the schedule", () => {
    expect(readSchedule({ ...schedule, broken: { engine: "lxd", name: "x", scheduledAt: 3 }, half: { engine: "docker" } })).toEqual(schedule);
    expect(readSchedule("not a schedule")).toEqual({});
  });

  it("is due once the engine in use runs none of your containers", () => {
    expect(dueNow(schedule, "wslc", [{ name: "shop-api-1", state: "running" }])).toEqual([]);
    expect(dueNow(schedule, "wslc", [{ name: "shop-api-1", state: "exited" }, { name: "quayside-helper-sp-1", state: "running" }])).toEqual(["wslc:wslc-cli-you"]);
    expect(dueNow(schedule, "docker", [])).toEqual(["docker:data"]);
    expect(dueNow(schedule, null, [])).toEqual([]);
    expect(dueNow(schedule, "wslc", undefined)).toEqual([]);
  });
});
