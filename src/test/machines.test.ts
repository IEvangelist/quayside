import { afterEach, describe, expect, it, vi } from "vitest";
import {
  currentRuns,
  dismissRun,
  factsLine,
  freeName,
  machineHref,
  nameProblem,
  nextRate,
  rateText,
  runKey,
  runOn,
  slotsLeft,
  snapshotsText,
  snapshotTime,
  startRun,
  userProblem,
  watchRun,
  type Machine,
  type MachineReport,
} from "../lib/machines";

const machine = (over: Partial<Machine> = {}): Machine => ({
  id: "wsl/dev",
  provider: "wsl",
  name: "dev",
  state: "running",
  default: false,
  version: 2,
  os: "Ubuntu 24.04 LTS",
  arch: "x86_64",
  cpus: null,
  memoryBytes: null,
  diskBytes: 4_200_000_000,
  diskLimitBytes: null,
  path: null,
  owner: "you",
  engine: null,
  docker: false,
  user: "dev",
  createdMs: null,
  image: "ubuntu-24.04",
  snapshots: { count: 0, bytes: 0, lastMs: null },
  note: null,
  can: {} as Machine["can"],
  ...over,
});

describe("machine names", () => {
  it("takes what every provider takes, and nothing already there", () => {
    expect(nameProblem("dev-box_2.test", [])).toBeNull();
    expect(nameProblem("  ", [])).toBe("Give the machine a name.");
    for (const bad of ["-dev", ".dev", "dev box", "dev.", "dév", "a".repeat(64), "../x"]) expect(nameProblem(bad, []), bad).toMatch(/^Use letters/);
    expect(nameProblem("Ubuntu", ["ubuntu"])).toBe("There's already a machine called Ubuntu.");
  });

  it("suggests the image's name, then numbers it past the ones taken", () => {
    expect(freeName("ubuntu", [])).toBe("ubuntu");
    expect(freeName("ubuntu", ["Ubuntu", "ubuntu-2"])).toBe("ubuntu-3");
  });

  it("checks a Linux user the way useradd does, and leaves root and empty to the distro", () => {
    expect(userProblem("")).toBeNull();
    expect(userProblem("dev_1")).toBeNull();
    expect(userProblem("root")).toMatch(/has root already/);
    for (const bad of ["Dev", "1dev", "dev box", "d".repeat(33)]) expect(userProblem(bad), bad).toMatch(/^Use lowercase/);
  });
});

/** Intl may put a non-breaking space before a unit. */
const plain = (s: string | null) => s?.replace(/\s/g, " ") ?? null;

describe("what a row says", () => {
  it("leaves WSL 2 unsaid and names WSL 1", () => {
    expect(plain(factsLine(machine()))).toBe("Ubuntu 24.04 LTS · 4.2 GB on the drive");
    expect(plain(factsLine(machine({ version: 1, diskBytes: null })))).toBe("Ubuntu 24.04 LTS · WSL 1");
    expect(plain(factsLine(machine({ provider: "lima", cpus: 4, memoryBytes: 4_000_000_000, diskBytes: null })))).toBe("Ubuntu 24.04 LTS · 4 CPUs · 4 GB memory");
  });

  it("counts snapshots with their size", () => {
    expect(plain(snapshotsText({ count: 0, bytes: 0, lastMs: null }))).toBe("No snapshots");
    expect(plain(snapshotsText({ count: 1, bytes: 920_000_000, lastMs: 1 }))).toBe("1 snapshot, 920 MB");
    expect(plain(snapshotsText({ count: 3, bytes: 0, lastMs: 1 }))).toBe("3 snapshots");
  });

  it("links to a machine with a name that needs escaping", () => {
    expect(machineHref({ provider: "wsl", name: "Ubuntu 24.04" }, "terminal")).toBe("/machines/wsl/Ubuntu%2024.04?tab=terminal");
  });

  it("says how many more snapshots fit before the oldest goes", () => {
    const three = Array.from({ length: 3 }, () => ({}) as never);
    expect(slotsLeft({ keep: 5, snapshots: three })).toBe(2);
    expect(slotsLeft({ keep: 3, snapshots: three })).toBe(0);
    expect(slotsLeft({ keep: 0, snapshots: three })).toBeNull();
  });

  it("reads a snapshot's time from its id when it has no other", () => {
    expect(snapshotTime({ takenMs: 0, id: "20261228-142501-2" })?.toISOString()).toBe("2026-12-28T14:25:01.000Z");
    expect(snapshotTime({ takenMs: 0, id: "before-upgrade" })).toBeNull();
  });
});

describe("bytes a second", () => {
  it("eases toward the newest sample and ignores a counter that went back", () => {
    expect(nextRate(null, 10_000_000, 0, 1000)).toBe(10_000_000);
    expect(nextRate(10_000_000, 30_000_000, 10_000_000, 1000)).toBe(13_000_000);
    expect(nextRate(5, 0, 100, 1000)).toBe(5);
    expect(nextRate(5, 100, 0, 0)).toBe(5);
  });

  it("says the speed, and the time left when the total is known", () => {
    expect(plain(rateText({ bytes: 100_000_000, total: 400_000_000 }, 10_000_000))).toBe("10 MB/s · about 30 s left");
    expect(plain(rateText({ bytes: 0, total: 6_000_000_000 }, 10_000_000))).toBe("10 MB/s · about 10 min left");
    expect(plain(rateText({ bytes: 100, total: null }, 10_000_000))).toBe("10 MB/s");
    expect(plain(rateText(null, 10))).toBeNull();
  });
});

const report = (over: Partial<MachineReport> = {}): MachineReport => ({
  action: "snapshot",
  provider: "wsl",
  machine: "dev",
  startedMs: 0,
  steps: [
    { id: "stop", title: "Stop dev", status: "pass", summary: "Stopped", elapsedMs: 400 },
    { id: "export", title: "Copy dev into a snapshot", status: "running", summary: "", elapsedMs: null },
  ],
  transfer: { bytes: 1_000_000, total: 4_000_000 },
  verdict: null,
  ...over,
});

/** A stand-in for Activity's runTask that runs the work at once and records what Activity was told. */
function activity() {
  const told = { output: [] as string[], transfers: [] as unknown[], done: null as null | { title: string; quiet?: () => boolean; quietFailure?: () => boolean }, outcome: null as null | Promise<unknown> };
  const runTask = vi.fn((_engine: string, _title: string, start: (id: string, out: (l: string) => void, xfer: (t: unknown) => void) => Promise<unknown>, done: { title: string; quiet?: () => boolean }) => {
    told.done = done;
    told.outcome = start(
      "job-1",
      (line) => told.output.push(line),
      (t) => told.transfers.push(t),
    ).catch((e) => e);
  });
  return { told, runTask };
}

describe("a run", () => {
  afterEach(() => dismissRun(runKey("snapshot", "wsl", "dev")));

  it("follows its reports, tells Activity each finished step and its bytes, and keeps the verdict", async () => {
    const { told, runTask } = activity();
    let send: (r: MachineReport) => void = () => {};
    let finish: (r: MachineReport) => void = () => {};
    const key = startRun(runTask, {
      kind: "snapshot",
      provider: "wsl",
      name: "dev",
      engine: "wslc",
      title: "Snapshot dev",
      done: "Took a snapshot of dev",
      work: (jobId, onReport) => {
        expect(jobId).toBe("job-1");
        send = onReport;
        return new Promise((resolve) => (finish = resolve));
      },
    });
    send(report());
    send(report({ transfer: { bytes: 2_000_000, total: 4_000_000 } }));
    expect(told.output).toEqual(["Stop dev: Stopped"]);
    expect(told.transfers).toEqual([
      { bytes: 1_000_000, total: 4_000_000 },
      { bytes: 2_000_000, total: 4_000_000 },
    ]);
    expect(runOn(currentRuns(), { provider: "wsl", name: "DEV" })?.key).toBe(key);
    const done = report({ steps: report().steps.map((s) => ({ ...s, status: "pass" })), transfer: null, verdict: { status: "pass", summary: "Took a snapshot of dev: 460 MB." } });
    finish(done);
    await told.outcome;
    const run = currentRuns().find((r) => r.key === key)!;
    expect(run.running).toBe(false);
    expect(run.report?.verdict?.summary).toBe("Took a snapshot of dev: 460 MB.");
    expect(runOn(currentRuns(), { provider: "wsl", name: "dev" })).toBeUndefined();
    dismissRun(key);
    expect(currentRuns().some((r) => r.key === key)).toBe(false);
  });

  it("toasts only when nobody is watching it", () => {
    const { told, runTask } = activity();
    const key = startRun(runTask, { kind: "snapshot", provider: "wsl", name: "dev", engine: "wslc", title: "Snapshot dev", done: "Took a snapshot of dev", work: () => new Promise(() => {}) });
    expect(told.done?.quiet?.()).toBe(true);
    watchRun(key, false);
    expect(told.done?.quiet?.()).toBe(false);
    expect(told.done?.quietFailure?.()).toBe(false);
  });

  it("keeps why it failed when no report said so", async () => {
    const { told, runTask } = activity();
    const key = startRun(runTask, {
      kind: "snapshot",
      provider: "wsl",
      name: "dev",
      engine: "wslc",
      title: "Snapshot dev",
      done: "Took a snapshot of dev",
      work: () => Promise.reject({ code: "invalidInput", message: "There's no machine called dev.", detail: null }),
    });
    await told.outcome;
    const run = currentRuns().find((r) => r.key === key)!;
    expect(run.running).toBe(false);
    expect(run.error?.message).toBe("There's no machine called dev.");
  });
});
