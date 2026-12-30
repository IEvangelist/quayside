/**
 * Long tables (docs/specs/retro-0.12.md, "retro-tables"): lists past the 120 rows where a table
 * renders only the rows in view.
 *
 *   ?scenario=tables-containers   three hundred running containers outside any app, with live CPU and memory
 *
 * The Volumes page's long list is the dialogs feature's `dialogs-many` (501 volumes).
 */
import type { Container, ContainerStats } from "../../../src/lib/api";
import type { Handler } from "../plumbing";
import { scenario } from "../world";
import { HOUR, ago, hex } from "../util";

const id = "tables";
export const scenarios = {
  [`${id}-containers`]: "Three hundred running containers outside any app, each with live CPU and memory.",
};

const COUNT = 300;
const MB = 1_000_000;

/** `COUNT` running containers made from one of the world's, named load-000 to load-299. */
const many = (template: Container): Container[] =>
  Array.from({ length: COUNT }, (_, i) => {
    const name = `load-${String(i).padStart(3, "0")}`;
    return { ...template, id: hex(`${id}-container-${i}`), name, state: "running", status: "Up 2 hours", composeProject: null, composeService: null, ports: [], createdAt: ago(2 * HOUR + i * 60) };
  });

/** Readings that move with each 3-second sample, so the CPU and memory cells have something to follow. */
function readings(list: Container[]): ContainerStats[] {
  const tick = Math.floor(Date.now() / 3000);
  return list.map((c, i) => ({
    id: c.id,
    name: c.name,
    cpuPercent: ((i * 37 + tick * 13) % 900) / 10,
    memoryUsedBytes: (32 + ((i * 7 + tick) % 480)) * MB,
    memoryLimitBytes: 2_000 * MB,
    netRxBytes: (i + 1) * tick * 4096,
    netTxBytes: (i + 1) * tick * 1024,
    blockReadBytes: 0,
    blockWriteBytes: 0,
    pids: 1 + (i % 7),
  }));
}

let made: Container[] | null = null;
const added = (base: Container[]) => (made ??= many(base.find((c) => c.state === "running") ?? base[0]));

export const wraps: Record<string, (base: Handler) => Handler> = {
  // Other scenarios keep the world's own answers, as they were.
  containers_list: (base) =>
    scenario === `${id}-containers`
      ? async (args) => {
          const list = (await base(args)) as Container[];
          return [...list, ...added(list)];
        }
      : base,
  containers_stats: (base) =>
    scenario === `${id}-containers`
      ? async (args) => {
          const stats = (await base(args)) as ContainerStats[];
          return made ? [...stats, ...readings(made)] : stats;
        }
      : base,
};
