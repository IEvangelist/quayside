/**
 * Shown in Labs right after the change timeline goes off: recording stopped, and here's what
 * Quayside still keeps, with Keep It (focused) or Delete. Loaded only when that happens.
 */
import { useQueryClient } from "@tanstack/react-query";
import { useId, useState } from "react";
import { useActivity } from "../lib/activity";
import type { EngineErrorPayload } from "../lib/api";
import { formatBytes, pluralize } from "../lib/format";
import { STATUS_KEY, timelineApi, useTimelineStatus } from "../lib/timeline";
import { Button } from "./ui";

export function TimelineKept({ onDone }: { onDone: () => void }) {
  const titleId = useId();
  const status = useTimelineStatus();
  const client = useQueryClient();
  const { notify } = useActivity();
  const [busy, setBusy] = useState(false);
  if (status.isPending) return null;
  const kept = status.data && status.data.bytes > 0 ? status.data : null;
  if (!kept) {
    return (
      <p className="labs-kept-none" role="status">
        Recording stopped. The change timeline kept nothing, so there's nothing to delete.
      </p>
    );
  }
  const remove = async () => {
    setBusy(true);
    try {
      client.setQueryData(STATUS_KEY, await timelineApi.clear());
      void client.invalidateQueries({ predicate: (q) => q.queryKey[1] === "timeline" });
      notify({ tone: "ok", title: "Deleted the recorded changes" }, "info");
      onDone();
    } catch (e) {
      notify({ tone: "danger", title: "Couldn't delete the recorded changes", description: (e as EngineErrorPayload).message }, "failure");
    } finally {
      setBusy(false);
    }
  };
  return (
    <div
      className="labs-confirm"
      role="group"
      aria-labelledby={titleId}
      aria-describedby={`${titleId}-detail`}
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          e.stopPropagation();
          onDone();
        }
      }}
    >
      <p className="labs-confirm-title" id={titleId}>
        Delete what it recorded?
      </p>
      <div id={`${titleId}-detail`} className="labs-confirm-detail">
        <p>
          Recording stopped. Quayside still keeps {formatBytes(kept.bytes)} it recorded for {pluralize(kept.files, "app or container", "apps and containers")}, and the Timeline tabs show it again if you
          turn the change timeline back on. Otherwise it goes after 30 days.
        </p>
      </div>
      <div className="labs-confirm-actions">
        <Button size="sm" autoFocus isDisabled={busy} onPress={onDone}>
          Keep It
        </Button>
        <Button size="sm" variant="danger" isPending={busy} isDisabled={busy} onPress={() => void remove()}>
          Delete Recorded Changes
        </Button>
      </div>
    </div>
  );
}
