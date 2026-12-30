import { listen } from "@tauri-apps/api/event";
import type { QueryClient } from "@tanstack/react-query";
import { call } from "./api";
import { REMOTE_KEY, type RemoteOverview, type RemoteView } from "./remoteEngines";

/**
 * Checking remote engines (`remote_engines_check`): the answer comes at once with the states
 * Quayside knows, and each engine's new state follows as `remote://state` when its own check ends,
 * so one host that doesn't answer holds back no other engine's card. Loaded when something first
 * checks, so the startup code doesn't carry it.
 */
export const STATE_EVENT = "remote://state";
/** The longest a check waits for its last state: past the backend's 20-second probe. */
const CHECK_LIMIT_MS = 25_000;

/** The later of two reads of one engine; a tie goes to `next`. */
const later = (known: RemoteView, next: RemoteView) => ((known.checkedMs ?? -1) > (next.checkedMs ?? -1) ? known : next);

/** `overview` with `view` in place of its engine's, unless the one there was read later. */
export function withState(overview: RemoteOverview, view: RemoteView): RemoteOverview {
  return { ...overview, engines: overview.engines.map((e) => (e.id === view.id ? later(e, view) : e)) };
}

/** A check's answer, keeping any engine whose new state arrived before the answer did. */
export function withAnswer(known: RemoteOverview | undefined, answer: RemoteOverview): RemoteOverview {
  if (!known) return answer;
  return { ...answer, engines: answer.engines.map((e) => later(known.engines.find((k) => k.id === e.id) ?? e, e)) };
}

let following: QueryClient | null = null;

/** Puts each engine's state in the remote engines' list as it arrives, from the first check on. */
async function follow(client: QueryClient) {
  if (following === client) return;
  following = client;
  await listen<RemoteView>(STATE_EVENT, ({ payload }) => client.setQueryData<RemoteOverview>(REMOTE_KEY, (o) => (o ? withState(o, payload) : o)));
}

/**
 * Reads each remote engine's state, all at once: every engine with `force`, else those not read in
 * the last minute. The list shows the known states at once and each new one as it arrives; this
 * resolves when the last has.
 */
export async function checkRemotes(client: QueryClient, force: boolean): Promise<void> {
  await follow(client);
  const arrived = new Set<string>();
  let waiting = new Set<string>();
  let finish = () => {};
  const finished = new Promise<void>((resolve) => (finish = resolve));
  const unlisten = await listen<RemoteView>(STATE_EVENT, ({ payload }) => {
    arrived.add(payload.id);
    if (waiting.delete(payload.id) && !waiting.size) finish();
  });
  try {
    const answer = await call<RemoteOverview>("remote_engines_check", { force });
    client.setQueryData<RemoteOverview>(REMOTE_KEY, (known) => withAnswer(known, answer));
    waiting = new Set(answer.engines.filter((e) => e.checking && !arrived.has(e.id)).map((e) => e.id));
    if (waiting.size) await Promise.race([finished, new Promise((resolve) => window.setTimeout(resolve, CHECK_LIMIT_MS))]);
  } finally {
    unlisten();
  }
}
