import { listen } from "@tauri-apps/api/event";
import { isPermissionGranted, requestPermission, sendNotification } from "@tauri-apps/plugin-notification";
import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef } from "react";
import { useActivity, type ToastContent } from "../lib/activity";
import { t } from "../lib/i18n";
import { bindListener } from "../lib/listen";
import { usePreferences } from "../lib/preferences";
import { EGRESS_EVENT, EGRESS_KEY, egressSentence, sandboxApi, type EgressRequest } from "../lib/sandboxes";

/** How recent a waiting request must be to announce when Quayside starts. */
const RECENT_MS = 120_000;

/** What a new request says in a toast and a notification. */
export function egressNotice(r: EgressRequest): { title: string; body: string } {
  return { title: egressSentence(r), body: t("sandboxEgress.waiting", "The gateway refused it and is waiting for you: allow it once, always for this sandbox, or deny it.") };
}

/** Whether the sandbox's request cards are already on screen, so a toast would only repeat them. */
function cardsShown(r: EgressRequest): boolean {
  const path = decodeURIComponent(window.location.hash.replace(/^#/, "").split("?")[0]);
  return path === "/sandboxes" || path === `/sandboxes/${r.sandbox}`;
}

/**
 * Tells you when a sandbox tries a host it isn't allowed: a toast with Review, unless its cards are
 * already on screen, and a desktop notification while Quayside is in the background and desktop
 * notifications are on. Requests raised before it was listening, such as while Quayside started,
 * are announced once when it mounts. Keeps the requests every card reads current. Renders nothing.
 */
export default function SandboxEgressListener(): null {
  const { notify } = useActivity();
  const client = useQueryClient();
  const { preferences } = usePreferences();
  const prefs = useRef(preferences);
  prefs.current = preferences;

  useEffect(() => {
    const announce = (toast: ToastContent | null, desktop: { title: string; body: string }) => {
      if (toast) notify(toast, "info");
      if (!prefs.current.desktopNotifications || document.hasFocus()) return;
      void (async () => {
        let granted = await isPermissionGranted();
        if (!granted) granted = (await requestPermission()) === "granted";
        if (granted) sendNotification(desktop);
      })();
    };
    const one = (r: EgressRequest) => {
      const notice = egressNotice(r);
      const href = `/sandboxes/${encodeURIComponent(r.sandbox)}`;
      announce(cardsShown(r) ? null : { tone: "warn", title: notice.title, description: notice.body, action: { label: t("sandboxEgress.review", "Review"), href } }, notice);
    };
    const keyOf = (r: EgressRequest) => `${r.sandbox}\n${r.host}\n${r.port ?? ""}`;
    let live = true;
    // An event carries the whole list, newer than the startup read: once one has come, the read's list is dropped.
    let heard = false;
    const told = new Set<string>();
    const registration = listen<{ requests: EgressRequest[]; raised: EgressRequest | null }>(EGRESS_EVENT, ({ payload }) => {
      heard = true;
      client.setQueryData(EGRESS_KEY, payload.requests);
      if (payload.raised) {
        told.add(keyOf(payload.raised));
        one(payload.raised);
      }
    });
    const off = bindListener(registration, EGRESS_EVENT);
    // Read what was raised before, once listening, so nothing raised in between is missed.
    const read = () =>
      void sandboxApi.egressRequests().then(
        (requests) => {
          if (!live || !requests) return;
          if (!heard) client.setQueryData(EGRESS_KEY, requests);
          const latest = heard ? (client.getQueryData<EgressRequest[]>(EGRESS_KEY) ?? []) : requests;
          const waiting = latest.filter((r) => r.state === "waiting" && Date.now() - r.lastMs < RECENT_MS && !cardsShown(r) && !told.has(keyOf(r)));
          if (waiting.length === 1) one(waiting[0]);
          else if (waiting.length > 1) {
            const title = t("sandboxEgress.several.title", { one: "Sandboxes asked for {{count}} host", other: "Sandboxes asked for {{count}} hosts" }, { count: waiting.length });
            const body = t("sandboxEgress.several.body", "Each is waiting for you to allow it or deny it.");
            announce({ tone: "warn", title, description: body, action: { label: t("sandboxEgress.review", "Review"), href: "/sandboxes" } }, { title, body });
          }
        },
        () => undefined,
      );
    void registration.then(read, read);
    return () => {
      live = false;
      off();
    };
  }, [notify, client]);
  return null;
}
