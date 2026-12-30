import { Pause, Play } from "lucide-react";
import { Button as AriaButton } from "react-aria-components";
import { useT } from "../lib/i18n";
import { resumeLiveUpdates, setLiveUpdatesPaused, useLiveUpdatesPaused } from "../lib/liveUpdates";
import { formatLocale } from "../lib/locale";
import { Button } from "./ui";

/** Pause Live Updates, or Resume while paused, beside charts that update in place (WCAG 2.2.2). */
export function LiveUpdatesButton() {
  const t = useT();
  const paused = useLiveUpdatesPaused();
  return (
    <Button size="sm" icon={paused ? Play : Pause} onPress={() => setLiveUpdatesPaused(!paused)}>
      {paused ? t("liveUpdates.resume", "Resume Live Updates") : t("liveUpdates.pause", "Pause Live Updates")}
    </Button>
  );
}

/** When live updates were paused, as the clock shows it. */
export function pausedTime(at: number): string {
  return new Intl.DateTimeFormat(formatLocale(), { timeStyle: "short" }).format(new Date(at));
}

/** The status bar's chip while live updates are paused, with Resume. */
export default function PausedChip({ at }: { at: number }) {
  const t = useT();
  return (
    <span className="statusbar-item statusbar-paused" title={t("liveUpdates.pausedSince", "Paused at {{time}}. Lists and charts stay as they were until you resume.", { time: pausedTime(at) })}>
      <Pause size={12} aria-hidden="true" />
      <span className="truncate">{t("liveUpdates.paused", "Live updates paused")}</span>
      <AriaButton className="statusbar-button statusbar-resume" onPress={resumeLiveUpdates}>
        {t("liveUpdates.resumeShort", "Resume")}
      </AriaButton>
    </span>
  );
}
