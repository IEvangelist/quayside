import { CircleCheck, FolderOpen, ScrollText } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { Button as AriaButton, Dialog, DialogTrigger, Heading, Link, Popover, Tooltip, TooltipTrigger } from "react-aria-components";
import { api } from "../lib/api";
import { CALL_LOG_INTERVAL, formatDuration, RECENT_LOG_INTERVAL, useCalls, type Call } from "../lib/diagnostics";
import { useT } from "../lib/i18n";
import { formatLocale } from "../lib/locale";
import { BACKGROUND, failed, KIND, outcomeLabel, slow } from "./calls";
import { Button, Segmented } from "./ui";

const SHOWN = 80;

/**
 * Failures as someone would count them: an app call that failed because the engine command under
 * it did shows up twice in the log, but it's one thing that went wrong.
 */
export function countFailures(calls: Call[]) {
  let count = 0;
  let last: Call | null = null;
  for (const c of calls.filter(failed).sort((a, b) => a.at - b.at)) {
    const echo: boolean = !!last && (last.kind === "ipc") !== (c.kind === "ipc") && Math.abs(c.at + c.durationMs - (last.at + last.durationMs)) < 2000;
    if (!echo) count++;
    last = echo ? null : c;
  }
  return count;
}
let formats: { locale: string | undefined; ago: Intl.RelativeTimeFormat; stamp: Intl.DateTimeFormat } | null = null;
/** The formatters for the window's language, rebuilt when it changes. */
function fmt() {
  const locale = formatLocale();
  if (!formats || formats.locale !== locale) {
    formats = { locale, ago: new Intl.RelativeTimeFormat(locale, { numeric: "auto", style: "short" }), stamp: new Intl.DateTimeFormat(locale, { dateStyle: "medium", timeStyle: "medium" }) };
  }
  return formats;
}

/** "now", "42 sec. ago", "5 min. ago", "3 hr. ago", "2 days ago": how long ago a call ran. */
export function formatAgo(at: number, now: number) {
  const { ago } = fmt();
  const s = Math.max(0, Math.round((now - at) / 1000));
  if (s < 5) return ago.format(0, "second");
  if (s < 60) return ago.format(-s, "second");
  if (s < 3600) return ago.format(-Math.floor(s / 60), "minute");
  if (s < 86400) return ago.format(-Math.floor(s / 3600), "hour");
  return ago.format(-Math.floor(s / 86400), "day");
}

function LedgerRow({ call: c, now, onOpen }: { call: Call; now: number; onOpen: () => void }) {
  const kind = KIND[c.kind];
  const KindIcon = kind.icon;
  const result = outcomeLabel(c);
  const ResultIcon = result.icon;
  const when = fmt().stamp.format(c.at);
  return (
    <li>
      <Link className="ledger-row" data-outcome={c.outcome} href={`/diagnostics?call=${encodeURIComponent(String(c.id))}`} onPress={onOpen}>
        <time className="ledger-time num" dateTime={new Date(c.at).toISOString()} title={when}>
          {formatAgo(c.at, now)}
        </time>
        <KindIcon size={13} className="subtle" aria-label={kind.label} />
        <span className="ledger-what">
          <span className="ledger-op mono" title={c.detail} translate="no">
            {c.operation}
          </span>
          {c.background && (
            <>
              <span className="visually-hidden">, </span>
              <span className="tag ledger-background" title={BACKGROUND.hint}>
                {BACKGROUND.label}
              </span>
            </>
          )}
        </span>
        <span className="ledger-ms num" data-slow={slow(c) || undefined}>
          {formatDuration(c.durationMs)}
        </span>
        <span className="lamp ledger-result" data-tone={result.tone}>
          <ResultIcon className="lamp-icon" size={13} aria-hidden="true" />
          {result.text}
        </span>
        {c.error && (
          <span className="ledger-error" title={c.error}>
            {c.error}
          </span>
        )}
      </Link>
    </li>
  );
}

function LedgerPanel({ calls, onClose }: { calls: Call[]; onClose: () => void }) {
  const t = useT();
  const [show, setShow] = useState<"all" | "failed">("all");
  const failures = useMemo(() => calls.filter(failed), [calls]);
  const source = show === "failed" ? failures : calls;
  const rows = source.slice(-SHOWN).reverse();
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const id = window.setInterval(() => setNow(Date.now()), 5000);
    return () => window.clearInterval(id);
  }, []);
  // New calls arrive between ticks; read the clock with them so they don't render as "in 3 sec."
  const at = Math.max(now, calls[calls.length - 1]?.at ?? 0);

  return (
    <Dialog className="ledger" aria-label={t("recentLog.title", "Recent log")}>
      <div className="ledger-head">
        <Heading slot="title" className="ledger-title">
          {t("recentLog.title", "Recent log")}
        </Heading>
        <Segmented<"all" | "failed">
          label={t("recentLog.show.label", "Show")}
          value={show}
          onChange={setShow}
          options={[
            { id: "all", label: t("recentLog.show.all", "Everything") },
            { id: "failed", label: failures.length ? t("recentLog.show.failedCount", "Failed · {{count}}", { count: failures.length }) : t("recentLog.show.failed", "Failed") },
          ]}
        />
      </div>
      {rows.length === 0 ? (
        <div className="ledger-empty" role="status">
          <span className="ledger-empty-icon" data-tone={show === "failed" ? "ok" : undefined} aria-hidden="true">
            {show === "failed" ? <CircleCheck size={22} /> : <ScrollText size={22} />}
          </span>
          <strong>{show === "failed" ? t("recentLog.empty.failed.title", "Nothing has failed") : t("recentLog.empty.all.title", "Nothing logged yet")}</strong>
          <span>
            {show === "failed"
              ? t("recentLog.empty.failed.body", "Everything Quayside ran recently went through.")
              : t("recentLog.empty.all.body", "Every engine command, registry request and app call Quayside makes shows up here as it happens.")}
          </span>
        </div>
      ) : (
        <ol className="ledger-list" tabIndex={0} aria-label={show === "failed" ? t("recentLog.list.failed", "Recent failures, newest first") : t("recentLog.list.all", "Recent calls, newest first")}>
          {rows.map((c) => (
            <LedgerRow key={c.id} call={c} now={at} onOpen={onClose} />
          ))}
        </ol>
      )}
      <div className="ledger-foot">
        <span className="subtle num">
          {source.length > SHOWN
            ? t("recentLog.foot.latest", "Latest {{shown}} of {{total}}", { shown: SHOWN, total: source.length })
            : t("recentLog.foot.entries", { one: "{{count}} entry", other: "{{count}} entries" }, { count: source.length })}
        </span>
        <span className="toolbar-spacer" />
        <Button size="sm" variant="quiet" icon={FolderOpen} onPress={() => void api.diagnosticsOpenLogs()}>
          {t("recentLog.foot.openFolder", "Open Log Folder")}
        </Button>
        <Link className="btn btn-sm" href="/diagnostics" onPress={onClose}>
          {t("recentLog.foot.diagnostics", "Open Diagnostics")}
        </Link>
      </div>
    </Dialog>
  );
}

/** The status bar's ledger: Quayside's own recent calls, a click away, with a count of new failures. */
export function RecentLog() {
  const t = useT();
  const [open, setOpen] = useState(false);
  const { calls } = useCalls(api.diagnosticsCalls, false, open ? CALL_LOG_INTERVAL : RECENT_LOG_INTERVAL);
  const [seen, setSeen] = useState(() => Date.now());
  // A background call that failed is in the ledger, but it wasn't anything you asked for.
  const unseen = useMemo(() => countFailures(calls.filter((c) => c.at > seen && !c.background)), [calls, seen]);
  const onOpenChange = (next: boolean) => {
    setOpen(next);
    setSeen(Date.now());
  };

  return (
    <DialogTrigger isOpen={open} onOpenChange={onOpenChange}>
      <TooltipTrigger delay={500}>
        <AriaButton
          className="statusbar-button statusbar-icon"
          aria-label={unseen ? t("recentLog.button.unseen", { one: "Recent log, {{count}} new failure", other: "Recent log, {{count}} new failures" }, { count: unseen }) : t("recentLog.title", "Recent log")}
        >
          <ScrollText size={14} aria-hidden="true" />
          {unseen > 0 && (
            <span className="statusbar-badge num" aria-hidden="true">
              {unseen > 9 ? "9+" : unseen}
            </span>
          )}
        </AriaButton>
        <Tooltip className="tooltip" offset={6}>
          {t("recentLog.title", "Recent log")}
        </Tooltip>
      </TooltipTrigger>
      <Popover className="popover popover-ledger" placement="top end" offset={6}>
        <LedgerPanel calls={calls} onClose={() => onOpenChange(false)} />
      </Popover>
    </DialogTrigger>
  );
}
