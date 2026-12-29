import { useIsFetching, useQueryClient } from "@tanstack/react-query";
import { RefreshCw } from "lucide-react";
import { useEffect, useState } from "react";
import { useActiveKind } from "../lib/engine";
import { formatDateTime, formatRelative } from "../lib/format";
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
 * no event. Beside it: when the page's list was last read, or that it's being read now. It watches
 * the list itself, so a poll re-renders the button and not the page.
 */
export function RefreshButton({ list }: { list: string }) {
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const queryKey = [engine, list];
  const fetching = useIsFetching({ queryKey, exact: true }) > 0;
  const updatedAt = queryClient.getQueryState(queryKey)?.dataUpdatedAt ?? 0;
  const [pressed, setPressed] = useState(false);
  const ago = useRelative(updatedAt);
  const busy = pressed || fetching;
  const when = busy ? "Refreshing…" : ago ? `Updated ${ago}` : "";
  return (
    <span className="refresh">
      <span className="refresh-when" title={updatedAt ? formatDateTime(updatedAt / 1000) : undefined}>
        {when}
      </span>
      <IconButton
        icon={RefreshCw}
        label="Refresh"
        tooltip={when ? `Refresh (F5) · ${when}` : "Refresh (F5)"}
        aria-keyshortcuts="F5"
        isPending={busy}
        onPress={() => {
          setPressed(true);
          void queryClient.invalidateQueries({ queryKey: [engine] }).finally(() => setPressed(false));
        }}
      />
    </span>
  );
}
