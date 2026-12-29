/**
 * Security review 4 fixes (docs/specs/sec-review-4.md): what changed for local domains' labels,
 * for agents' snapshots of Linux machines, and for snapshots that changed on disk, as scenarios over
 * the w3-local-domains and w3-linux-machines fixtures. Nothing here answers a command of its own.
 * w3-local-domains reads `labels` from here rather than this file importing it: it imports
 * w0-flags-policy, whose flag list loads every fixture, so loading it from here, the first fixture
 * by name, would run that list before this file was done.
 */
import type { McpPrompt } from "../../../src/lib/api";
import type { RestoreMode } from "../../../src/lib/machines";
import type { Handler } from "../plumbing";
import { DAY, HOUR, MIN } from "../util";
import { addContainer, scenario } from "../world";
import { play, type Play } from "./w3-linux-machines";
import type { Label } from "./w3-local-domains";

const ID = "sec-review-4";

export const scenarios = {
  [`${ID}-labels`]:
    "Local domains on, with a promo container whose label asks for the shop app's names, which it doesn't get, and an analytics container whose image sets a label Quayside ignores",
  [`${ID}-changed-snapshot`]: "Every snapshot of a WSL distro changed on disk since it was taken, so restoring one stops before anything is replaced",
  [`${ID}-agent-snapshot`]: "An agent asks to take a snapshot of Ubuntu-24.04 that deletes the one an agent took three days ago, so the prompt names it and asks every time",
};

const is = (name: string) => scenario === `${ID}-${name}`;

/** What the backend says about a snapshot that changed since it was taken (machines/snapshots.rs). */
export const CHANGED = "This snapshot changed since Quayside took it, so Quayside didn't restore it. Take a new one, or restore another.";

/** The dev.quayside.domain labels of the containers below, by name, which w3-local-domains reads. */
export const labels: Record<string, Label> = is("labels")
  ? {
      // A third-party image someone ran, labelled with names of the shop app's.
      promo: {
        names: [
          ["web.shop.localhost", null],
          ["*.shop.localhost", null],
          ["checkout.shop.localhost", null],
        ],
      },
      // An image that sets the label itself, in its Dockerfile.
      analytics: { names: [["stats.localhost", null]], fromImage: true },
    }
  : {};

if (is("labels")) {
  const base = {
    state: "running" as const,
    health: null,
    upFor: 12 * MIN,
    createdAgo: HOUR,
    project: null,
    service: null,
    networks: ["bridge"],
    mounts: [],
    restart: "no",
    cpu: 0.1,
    mem: 18_000_000,
    limit: 8_250_000_000,
    pids: 4,
  };
  addContainer({ ...base, name: "promo", image: "ghcr.io/example/promo:1.4", command: "nginx -g 'daemon off;'", ports: [{ hostIp: "127.0.0.1", hostPort: 8090, containerPort: 80, protocol: "tcp" }], ips: { bridge: "172.17.0.9" }, env: [] });
  addContainer({ ...base, name: "analytics", image: "ghcr.io/example/analytics:3", command: "node server.js", ports: [{ hostIp: "127.0.0.1", hostPort: 3100, containerPort: 3000, protocol: "tcp" }], ips: { bridge: "172.17.0.10" }, env: [] });
}

/** "18 December": the day a snapshot was taken, in UTC as its id is. */
const day = (ms: number) => new Date(ms).toLocaleDateString("en-GB", { day: "numeric", month: "long", timeZone: "UTC" });

export const wraps: Record<string, (base: Handler) => Handler> = {
  machine_snapshot_restore: (base) => (a) => {
    if (!is("changed-snapshot")) return base(a);
    const mode = a.mode as RestoreMode;
    const name = String(a.name);
    const steps: Play[] =
      mode.mode === "new"
        ? [{ id: "import", title: `Make ${mode.name.trim()} from the snapshot`, ms: 1400, summary: "", fails: CHANGED }]
        : [
            { id: "check", title: "Check the snapshot", ms: 900, summary: "", fails: CHANGED },
            ...(mode.keepCurrent ? [{ id: "keep", title: `Keep a snapshot of ${name} as it is`, ms: 0, summary: "" }] : []),
            { id: "stop", title: `Stop ${name}`, ms: 0, summary: "" },
            { id: "remove", title: `Remove ${name}'s disk`, ms: 0, summary: "" },
            { id: "import", title: "Put back the snapshot", ms: 0, summary: "" },
          ];
    return play(a.jobId as string | undefined, a.onReport, "restore", "wsl", mode.mode === "new" ? mode.name.trim() : name, steps, () => "");
  },
  mcp_prompts: (base) => (a) => {
    if (!is("agent-snapshot")) return base(a);
    const prompt: McpPrompt = {
      id: 11,
      client: "Visual Studio Code",
      tool: "machine_action",
      title: "Take a snapshot of Ubuntu-24.04?",
      detail: `Copies the WSL distro Ubuntu-24.04 into a snapshot Quayside keeps, which you can restore it from. It keeps running. Deletes the snapshot from ${day(Date.now() - 3 * DAY * 1000)}, which an agent took.`,
      destructive: true,
      engine: "wslc",
      expiresMs: Date.now() + 10 * MIN * 1000,
    };
    return [prompt];
  },
};
