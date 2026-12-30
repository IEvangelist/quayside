import { useIsFetching, useQueryClient, type QueryKey } from "@tanstack/react-query";
import { RefreshCw } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { useActiveKindOrNull } from "../lib/engine";
import { formatDateTime, formatRelative } from "../lib/format";
import { useT } from "../lib/i18n";
import { REFRESHED_MS, refreshEngine, showingRefreshButton, useRefreshState } from "../lib/refresh";
import { IconButton } from "./ui";

/** `updatedAt` as "now" or "2 minutes ago", kept current; re-renders only when the words change. */
function useRelative(updatedAt: number, interval = 15_000) {
  const say = () => (updatedAt ? formatRelative(updatedAt / 1000) : "");
  const [, setShown] = useState(say);
  useEffect(() => {
    const timer = window.setInterval(() => setShown(updatedAt ? formatRelative(updatedAt / 1000) : ""), interval);
    return () => window.clearInterval(timer);
  }, [updatedAt, interval]);
  return say();
}

/**
 * Reads everything the engine shows again, as F5 does, for changes made outside Quayside that sent
 * no event. Beside it: when the page's list was last read, that it's being read now, or, for a
 * moment after you asked, that it was. It watches the list itself, so a poll re-renders the button
 * and not the page.
 *
 * Every list page has one, in the same place (DESIGN.md, Header Actions). `list` is the engine list
 * the page shows, or `watch` any other query whose time it gives. `also` reads what else the page
 * shows, such as Ports checking its ports again, and runs with F5 too; `busy` covers work the page
 * started on its own.
 */
export function RefreshButton({ list, watch, also, busy: working }: { list?: string; watch?: QueryKey; also?: () => Promise<unknown>; busy?: boolean }) {
  // The Engines page shows it before any engine is in use, so it can't insist on one.
  const engine = useActiveKindOrNull();
  const queryClient = useQueryClient();
  const queryKey = watch ?? [engine, list];
  const fetching = useIsFetching({ queryKey, exact: true }) > 0;
  const updatedAt = queryClient.getQueryState(queryKey)?.dataUpdatedAt ?? 0;
  const manual = useRefreshState();
  const [, rerender] = useState(0);
  const extra = useRef(also);
  useLayoutEffect(() => {
    extra.current = also;
  });
  useEffect(() => showingRefreshButton(extra), []);
  const left = manual.doneAt + REFRESHED_MS - Date.now();
  useEffect(() => {
    if (left <= 0) return;
    const timer = window.setTimeout(() => rerender((n) => n + 1), left);
    return () => window.clearTimeout(timer);
  }, [manual.doneAt, left > 0]);
  const ago = useRelative(updatedAt);
  const t = useT();
  const busy = manual.busy || fetching || !!working;
  const refreshed = !busy && left > 0;
  const refreshedText = t("refresh.done", "Refreshed");
  const when = busy ? t("refresh.busy", "Refreshing…") : refreshed ? refreshedText : ago ? t("refresh.updated", "Updated {{ago}}", { ago }) : "";
  const label = t("refresh.label", "Refresh");
  const tooltip = t("refresh.tooltip", "Refresh ({{key}})", { key: "F5" });
  return (
    <span className="refresh">
      <span className="refresh-when" title={updatedAt ? formatDateTime(updatedAt / 1000) : undefined}>
        {when}
      </span>
      <span className="visually-hidden" role="status">
        {refreshed ? refreshedText : ""}
      </span>
      <IconButton
        icon={RefreshCw}
        label={label}
        tooltip={when ? `${tooltip} · ${when}` : tooltip}
        aria-keyshortcuts="F5"
        isPending={busy}
        onPress={() => void refreshEngine(queryClient, engine)}
      />
    </span>
  );
}
