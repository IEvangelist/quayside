/**
 * Docker clients (docs/specs/docker-clients.md): a test run whose client sent its W3C trace
 * context, so the Tests page shows the trace each container was created in; and on macOS and
 * Linux, the Docker API's one socket, which every client reads the same way, so Settings has no
 * Copy for there. On Windows, Copy for reads the pipes docker_api_status lists
 * (demo/fixtures/handlers.ts), and the default pipe's other states come from there and from
 * sec-dockerapi-pipe.ts's scenarios.
 */
import type { DockerApiStatus } from "../../../src/lib/api";
import type { SessionDetail } from "../../../src/lib/tests";
import type { Handler } from "../plumbing";
import { onLinux, onMac, scenario } from "../world";

const ID = "docker-clients";

export const scenarios = {
  [`${ID}-traced`]: "Testcontainers for Go's inventory run sent its trace context, so each container it made shows the trace it was created in",
};

/** The inventory run's containers, by name, and the trace each was created in: one test made the cache and the database, another the web server. */
const TRACES: Record<string, string> = {
  practical_hodgkin: "4bf92f3577b34da6a3ce929d0e0e4736",
  zealous_payne: "4bf92f3577b34da6a3ce929d0e0e4736",
  eager_lamport: "0af7651916cd43dd8448eb211c80319c",
};

/** Where Quayside's socket is: a private folder in the user's runtime folder, or in TMPDIR on a Mac (src-tauri/src/mcp/pipe.rs). */
const SOCKET = onMac ? "/var/folders/qd/5k3t0bmn0bd4b1c2x8y9z0w40000gn/T/quayside-501/docker.sock" : "/run/user/1000/quayside-1000/docker.sock";

export const handlers: Record<string, Handler> = {};

/** On macOS and Linux: one socket, and no default pipe, which is Windows'. */
async function sockets(status: Promise<unknown> | unknown): Promise<unknown> {
  const s = (await status) as DockerApiStatus;
  if (!(onMac || onLinux) || !s.enabled) return s;
  const own = s.endpoints[0];
  return { ...s, endpoints: own ? [{ ...own, address: SOCKET, dockerHost: `unix://${SOCKET}` }] : [] };
}

export const wraps: Record<string, (base: Handler) => Handler> = {
  tests_session: (base) => async (args) => {
    const detail = (await base(args)) as SessionDetail;
    if (scenario !== `${ID}-traced`) return detail;
    return { ...detail, lanes: detail.lanes.map((c) => (c.name && TRACES[c.name] ? { ...c, traceId: TRACES[c.name] } : c)) };
  },
  docker_api_status: (base) => (args) => sockets(base(args)),
  docker_api_set: (base) => (args) => sockets(base(args)),
  docker_context_set: (base) => (args) => sockets(base(args)),
};
