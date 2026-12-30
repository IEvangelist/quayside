/**
 * Running a container from Containers (docs/specs/retro-0.12.md, retro-everyday).
 *
 * `?scenario=retro-everyday-empty` has no containers but the usual images, so Containers shows its
 * empty state with Run… and Templates. A container run from there joins the list, running, as the
 * engine would list it.
 */
import type { Container, RunSpec } from "../../../src/lib/api";
import type { Handler } from "../plumbing";
import { scenario } from "../world";

const ID = "retro-everyday";
const is = (name: string) => scenario === `${ID}-${name}`;

export const scenarios = {
  [`${ID}-empty`]: "No containers yet, with the usual images: Containers shows Run… and Templates, and a container run from there joins the list.",
};

/** What was run in the empty scenario, newest first. */
const ran: Container[] = [];

function fromSpec(id: string, spec: RunSpec): Container {
  const name = spec.name || `${spec.image.replace(/^.*\//, "").replace(/[:@].*$/, "")}-${id.slice(0, 4)}`;
  return {
    id,
    name,
    image: spec.image,
    command: spec.command ?? "",
    state: "running",
    health: null,
    status: "Up Less than a second",
    createdAt: Math.floor(Date.now() / 1000),
    ports: (spec.ports ?? []).map((p) => ({ hostIp: "0.0.0.0", hostPort: p.hostPort ?? 32768 + p.containerPort, containerPort: p.containerPort, protocol: p.protocol })),
    composeProject: null,
    composeService: null,
    networks: ["bridge"],
  };
}

export const wraps: Record<string, (base: Handler) => Handler> = {
  containers_list: (base) => (a) => (is("empty") ? [...ran] : base(a)),
  containers_stats: (base) => (a) => (is("empty") ? [] : base(a)),
  container_run: (base) => async (a) => {
    const id = (await base(a)) as string;
    if (is("empty")) ran.unshift(fromSpec(id, a.spec as RunSpec));
    return id;
  },
};
