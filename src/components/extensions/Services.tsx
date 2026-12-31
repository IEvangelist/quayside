import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useRef, useState } from "react";
import { useActivity } from "../../lib/activity";
import { useT } from "../../lib/i18n";
import { bindListener } from "../../lib/listen";
import { running, useQuaysideExtensions, type ToolCallEvent } from "../../lib/quaysideExtensions";
import { QEXT_RELOAD, QEXT_TOOL, serveCommands } from "../../lib/quaysideExtensionsHost";
import { ServiceFrame } from "./Frame";

/**
 * Runs extensions' tools for agents and their palette commands, each in a hidden frame of the
 * extension's page. A frame loads on its extension's first call and unloads after two minutes
 * without one, so an extension that nobody calls costs nothing. Mounted while the flag is on.
 */

/** A frame unloads after this long without a call. */
export const IDLE_MS = 120_000;
/** A page that hasn't said it's ready by now is given up on. */
export const READY_MS = 20_000;

interface Slot {
  ready: boolean;
  queue: [event: string, data: unknown][];
  post: ((event: string, data: unknown) => void) | null;
  timer: number;
}

export default function ExtensionServices() {
  const t = useT();
  const { data } = useQuaysideExtensions();
  const extensions = running(data);
  const [ids, setIds] = useState<string[]>([]);
  const slots = useRef(new Map<string, Slot>());
  const known = useRef(extensions);
  known.current = extensions;
  const { notify } = useActivity();

  const unload = useCallback((id: string) => {
    const slot = slots.current.get(id);
    if (slot) window.clearTimeout(slot.timer);
    slots.current.delete(id);
    setIds((list) => list.filter((x) => x !== id));
  }, []);

  const idle = useCallback(
    (id: string, slot: Slot) => {
      window.clearTimeout(slot.timer);
      slot.timer = window.setTimeout(() => unload(id), IDLE_MS);
    },
    [unload],
  );

  const failed = useCallback(
    (id: string, why: string) => {
      const slot = slots.current.get(id);
      const name = known.current.find((e) => e.manifest.id === id)?.manifest.name ?? id;
      if (slot?.queue.some(([event]) => event === "command")) notify({ tone: "danger", title: t("extensionServices.startFailed", "{{name}} didn't start", { name }), description: why }, "failure");
      unload(id);
    },
    [notify, unload, t],
  );

  const deliver = useCallback(
    (id: string, event: string, payload: unknown) => {
      const ext = known.current.find((e) => e.manifest.id === id);
      if (!ext) {
        if (event === "command") {
          notify(
            { tone: "warn", title: t("extensionServices.off.title", "That extension is turned off"), description: t("extensionServices.off.body", "Turn it on in Extensions to use its commands.") },
            "info",
          );
        }
        return;
      }
      let slot = slots.current.get(id);
      if (!slot) {
        const fresh: Slot = { ready: false, queue: [], post: null, timer: 0 };
        fresh.timer = window.setTimeout(
          () =>
            !fresh.ready &&
            failed(id, t("extensionServices.timeout", { one: "Its page didn't load within {{count}} second.", other: "Its page didn't load within {{count}} seconds." }, { count: READY_MS / 1000 })),
          READY_MS,
        );
        slots.current.set(id, fresh);
        setIds((list) => (list.includes(id) ? list : [...list, id]));
        slot = fresh;
      }
      if (slot.ready && slot.post) {
        slot.post(event, payload);
        idle(id, slot);
      } else {
        slot.queue.push([event, payload]);
      }
    },
    [failed, idle, notify, t],
  );

  const ready = useCallback(
    (id: string) => {
      const slot = slots.current.get(id);
      if (!slot?.post) return;
      slot.ready = true;
      for (const [event, payload] of slot.queue.splice(0)) slot.post(event, payload);
      idle(id, slot);
    },
    [idle],
  );

  useEffect(() => bindListener(listen<ToolCallEvent>(QEXT_TOOL, ({ payload }) => deliver(payload.extension, "tool", payload)), QEXT_TOOL), [deliver]);
  useEffect(() => serveCommands((id, command) => deliver(id, "command", { command })), [deliver]);
  // A dev folder that changed loads fresh on its next call.
  useEffect(() => bindListener(listen<string>(QEXT_RELOAD, ({ payload }) => slots.current.has(payload) && unload(payload)), QEXT_RELOAD), [unload]);
  // One turned off or removed goes at once.
  useEffect(() => {
    for (const id of slots.current.keys()) if (!extensions.some((e) => e.manifest.id === id)) unload(id);
  }, [extensions, unload]);
  useEffect(() => () => slots.current.forEach((slot) => window.clearTimeout(slot.timer)), []);

  return (
    <div className="qext-services" hidden>
      {ids.map((id) => {
        const ext = extensions.find((e) => e.manifest.id === id);
        return (
          ext && (
            <ServiceFrame
              key={id}
              ext={ext}
              onReady={() => ready(id)}
              onPost={(post) => {
                const slot = slots.current.get(id);
                if (slot) slot.post = post;
              }}
              onFailed={(why) => failed(id, why)}
            />
          )
        );
      })}
    </div>
  );
}
