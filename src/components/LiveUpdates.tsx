import { lazy, Suspense, useEffect, useRef, useState } from "react";
import { useT } from "../lib/i18n";
import { useLiveUpdatesPausedAt } from "../lib/liveUpdates";

/** The chip and its Resume button load with the first pause; only the live region is there from the start. */
const PausedChip = lazy(() => import("./LiveUpdatesControls"));

/**
 * In the status bar while live updates are paused, with Resume. Pausing and resuming are said once
 * through its live region, wherever they were done from.
 */
export function LiveUpdatesStatus() {
  const t = useT();
  const at = useLiveUpdatesPausedAt();
  const [said, setSaid] = useState("");
  const was = useRef(at);
  useEffect(() => {
    if ((was.current === null) === (at === null)) return;
    was.current = at;
    setSaid(
      at === null
        ? t("liveUpdates.resumed", "Live updates resumed.")
        : t("liveUpdates.pausedSaid", "Live updates paused. Lists and charts stay as they are until you resume."),
    );
  }, [at, t]);
  return (
    <>
      <span className="visually-hidden" role="status">
        {said}
      </span>
      {at !== null && (
        <Suspense fallback={null}>
          <PausedChip at={at} />
        </Suspense>
      )}
    </>
  );
}