/**
 * Shown in Labs right after the change timeline goes off: recording stopped, and here's what
 * Quayside still keeps, with Keep It (focused) or Delete. Loaded only when that happens.
 */
import { useQueryClient } from "@tanstack/react-query";
import { useId, useState } from "react";
import { useActivity } from "../lib/activity";
import type { EngineErrorPayload } from "../lib/api";
import { formatBytes } from "../lib/format";
import { useT } from "../lib/i18n";
import { STATUS_KEY, timelineApi, useTimelineStatus } from "../lib/timeline";
import { Button } from "./ui";

export function TimelineKept({ onDone }: { onDone: () => void }) {
  const t = useT();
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
        {t("timelineKept.nothing", "Recording stopped. The change timeline kept nothing, so there's nothing to delete.")}
      </p>
    );
  }
  const remove = async () => {
    setBusy(true);
    try {
      client.setQueryData(STATUS_KEY, await timelineApi.clear());
      void client.invalidateQueries({ predicate: (q) => q.queryKey[1] === "timeline" });
      notify({ tone: "ok", title: t("timelineKept.deleted", "Deleted the recorded changes") }, "info");
      onDone();
    } catch (e) {
      notify({ tone: "danger", title: t("timelineKept.deleteFailed", "Couldn't delete the recorded changes"), description: (e as EngineErrorPayload).message }, "failure");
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
        {t("timelineKept.title", "Delete what it recorded?")}
      </p>
      <div id={`${titleId}-detail`} className="labs-confirm-detail">
        <p>
          {t(
            "timelineKept.detail",
            {
              one: "Recording stopped. Quayside still keeps {{size}} it recorded for {{count}} app or container, and the Timeline tabs show it again if you turn the change timeline back on. Otherwise it goes after 30 days.",
              other: "Recording stopped. Quayside still keeps {{size}} it recorded for {{count}} apps and containers, and the Timeline tabs show it again if you turn the change timeline back on. Otherwise it goes after 30 days.",
            },
            { count: kept.files, size: formatBytes(kept.bytes) },
          )}
        </p>
      </div>
      <div className="labs-confirm-actions">
        <Button size="sm" autoFocus isDisabled={busy} onPress={onDone}>
          {t("timelineKept.keep", "Keep It")}
        </Button>
        <Button size="sm" variant="danger" isPending={busy} isDisabled={busy} onPress={() => void remove()}>
          {t("timelineKept.delete", "Delete Recorded Changes")}
        </Button>
      </div>
    </div>
  );
}
