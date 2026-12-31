/**
 * Dialogs that fit their content and the window (docs/specs/dialogs.md): bulk confirmations over
 * volumes whose names are 64-character ids, the way Compose and `docker run -v /data` leave them.
 *
 *   ?scenario=dialogs-volumes   eight anonymous volumes and shop_pgdata, which shop-db-1 uses
 *   ?scenario=dialogs-many      five hundred anonymous volumes and shop_pgdata, for timing the confirmation
 *   ?scenario=dialogs-networks  two networks nothing is connected to, beside the shop's and the built-in ones
 *
 * Which volumes stay comes from `volumes_used_by` (demo/fixtures/features/leftovers.ts), which answers
 * from the world's containers in every scenario.
 */
import type { Network, Volume } from "../../../src/lib/api";
import type { Handler } from "../plumbing";
import { scenario } from "../world";
import { DAY, HOUR, ago, hex } from "../util";

const id = "dialogs";
export const scenarios = {
  [`${id}-volumes`]: "Eight anonymous volumes with 64-character names, and shop_pgdata, which a container uses.",
  [`${id}-many`]: "Five hundred anonymous volumes with 64-character names, and shop_pgdata, which a container uses.",
  [`${id}-networks`]: "Two networks nothing is connected to, beside the shop's networks and the built-in ones.",
};

/** Networks an old project left behind, which no container uses. */
const leftNetworks: Network[] = ["old-blog_default", "scratch-net"].map((name, i) => ({
  id: hex(`${id}-network-${name}`),
  name,
  driver: "bridge",
  internal: false,
  ipv6: false,
  builtin: false,
  createdAt: ago((12 + i) * DAY),
}));

/** `count` volumes named by 64-character ids, newest first. */
const anonymous = (count: number): Volume[] =>
  Array.from({ length: count }, (_, i) => {
    const name = hex(`${id}-volume-${i}`);
    return { name, driver: "local", mountpoint: `/var/lib/docker/volumes/${name}/_data`, createdAt: ago(2 * HOUR + i * DAY) };
  });

const lists = new Map<string, number>([
  [`${id}-volumes`, 8],
  [`${id}-many`, 500],
]);

/** The volumes a scenario shows: its anonymous ones, and the one the shop's database uses. */
const listed = (count: number, base: Volume[]) => [...anonymous(count), ...base.filter((v) => v.name === "shop_pgdata")];

export const wraps: Record<string, (base: Handler) => Handler> = {
  volumes_list: (base) => async (args) => {
    const count = lists.get(scenario);
    return count === undefined ? base(args) : listed(count, (await base(args)) as Volume[]);
  },
  networks_list: (base) => async (args) => (scenario === `${id}-networks` ? [...((await base(args)) as Network[]), ...leftNetworks] : base(args)),
};
