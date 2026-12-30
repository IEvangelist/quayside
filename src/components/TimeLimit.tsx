import { Hourglass, TimerReset } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import type { EngineErrorPayload } from "../lib/api";
import { useT } from "../lib/i18n";
import { formatLocale } from "../lib/locale";
import { secondsLeft, warning, WARN_MS, type TimeLimit } from "../lib/timeLimits";
import { Banner, Button } from "./ui";

/** The clock, read again each second while a warning counts down and once when one should start. */
function useWarningClock(expiresMs: number): number {
  const [now, setNow] = useState(() => Date.now());
  const warn = warning(expiresMs, now);
  useEffect(() => {
    const left = expiresMs - Date.now();
    if (left <= 0) return;
    if (!warn && left > WARN_MS) {
      const wake = window.setTimeout(() => setNow(Date.now()), left - WARN_MS);
      return () => window.clearTimeout(wake);
    }
    const tick = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(tick);
  }, [expiresMs, warn]);
  return now;
}

/**
 * The last 20 seconds of a request that counts as Deny when its time runs out (WCAG 2.2.1). It
 * says so once through its live region, counts down where you can see it, and offers More Time,
 * which adds 2 minutes, up to 10 times. Before then it shows nothing.
 */
export function TimeLimitWarning({ limit, onMoreTime }: { limit: TimeLimit; onMoreTime: () => Promise<TimeLimit> }) {
  const t = useT();
  const { expiresMs } = limit;
  const now = useWarningClock(expiresMs);
  const [spoken, setSpoken] = useState("");
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);
  const warned = useRef<number | null>(null);
  const shown = warning(expiresMs, now);
  const canExtend = (limit.moreTimeLeft ?? 0) > 0;

  // Said once for each deadline, not with every second of the countdown.
  useEffect(() => {
    if (!shown || warned.current === expiresMs) return;
    warned.current = expiresMs;
    setSpoken(
      canExtend
        ? t("timeLimit.spoken", "Less than {{seconds}} seconds left before this counts as Deny. More Time gives it 2 more minutes.", { seconds: WARN_MS / 1000 })
        : t("timeLimit.spokenLast", "Less than {{seconds}} seconds left before this counts as Deny. It can't be given more time.", { seconds: WARN_MS / 1000 }),
    );
  }, [shown, expiresMs, canExtend, t]);

  const moreTime = async () => {
    setBusy(true);
    setFailure(null);
    try {
      const next = await onMoreTime();
      const at = new Intl.DateTimeFormat(formatLocale(), { timeStyle: "short" }).format(new Date(next.expiresMs));
      setSpoken(t("timeLimit.added", "Added 2 minutes. It counts as Deny at {{time}}.", { time: at }));
    } catch (e) {
      setFailure((e as EngineErrorPayload).message);
    } finally {
      setBusy(false);
    }
  };

  const seconds = secondsLeft(expiresMs, now);
  return (
    <div className="time-limit">
      <span className="visually-hidden" aria-live="assertive" aria-atomic="true">
        {spoken}
      </span>
      {shown && (
        <Banner
          quiet
          tone="warn"
          icon={Hourglass}
          title={t("timeLimit.left", { one: "{{count}} second left before this counts as Deny", other: "{{count}} seconds left before this counts as Deny" }, { count: seconds })}
          actions={
            canExtend && (
              <Button size="sm" icon={TimerReset} isPending={busy} onPress={() => void moreTime()}>
                {t("timeLimit.moreTime", "More Time")}
              </Button>
            )
          }
        >
          {failure ?? (canExtend ? t("timeLimit.hint", "More Time gives you 2 more minutes to decide.") : t("timeLimit.last", "It already had all the extra time it can get."))}
        </Banner>
      )}
    </div>
  );
}
