import { Circle, CircleCheck, CircleDashed, CircleMinus, type LucideIcon } from "lucide-react";
import type { CSSProperties } from "react";
import { useT } from "../lib/i18n";
import { formatSpan, language, lanes as layOut, readyWord, ticks, type Lane, type Mark, type SessionView, type TestContainer } from "../lib/tests";

const MARKS: Record<Mark["kind"], { icon: LucideIcon; tone: string; filled?: boolean }> = {
  created: { icon: CircleDashed, tone: "idle" },
  started: { icon: Circle, tone: "ok", filled: true },
  ready: { icon: CircleCheck, tone: "ok" },
  exited: { icon: Circle, tone: "idle" },
  removed: { icon: CircleMinus, tone: "idle" },
};

/** A session's language as an icon: a short mark in a tinted well. */
export function LangMark({ lang, size = "md" }: { lang: string | null; size?: "sm" | "md" }) {
  const l = language(lang);
  return (
    <span className="lang-mark" data-size={size} data-color={l.color} aria-hidden="true" translate="no">
      {l.mark}
    </span>
  );
}

function MarkLamp({ mark, from, container }: { mark: Mark; from: number; container: TestContainer }) {
  const t = useT();
  const spec = MARKS[mark.kind];
  const Icon = spec.icon;
  const word = mark.kind === "ready" ? readyWord(container) : mark.label.split(":")[0];
  return (
    <span className="lane-mark" data-kind={mark.kind} data-tone={spec.tone} style={{ "--x": `${mark.x}%` } as CSSProperties} title={t("testSwimlane.mark.title", "{{mark}} at {{time}}", { mark: mark.label, time: formatSpan(mark.at - from) })}>
      <Icon size={12} strokeWidth={2.5} fill={spec.filled ? "currentColor" : "none"} aria-hidden="true" />
      <span className="visually-hidden">{word}</span>
    </span>
  );
}

function LaneRow({ lane, from, end }: { lane: Lane; from: number; end: number | null }) {
  const t = useT();
  const c = lane.container;
  return (
    <li className="lane" data-ryuk={c.ryuk || undefined} data-open={lane.open || undefined}>
      <span className="visually-hidden">{lane.summary}</span>
      <span className="lane-name" aria-hidden="true">
        <span className="mono truncate" title={c.name ?? c.id} translate="no">
          {lane.name}
        </span>
        <span className="lane-image mono truncate" title={c.image} translate="no">
          {c.ryuk ? t("testSwimlane.lane.reaper", "Testcontainers' reaper") : (c.image ?? "")}
        </span>
      </span>
      <span className="lane-track" aria-hidden="true">
        {end != null && <span className="lane-end" style={{ "--x": `${end}%` } as CSSProperties} />}
        {lane.stretches.map((s, i) => (
          <span key={i} className="lane-stretch" data-kind={s.kind} style={{ "--from": `${s.from}%`, "--to": `${s.to}%` } as CSSProperties} />
        ))}
        {lane.marks.map((m) => (
          <MarkLamp key={m.kind} mark={m} from={from} container={c} />
        ))}
      </span>
    </li>
  );
}

/**
 * The swimlane timeline: one lane per container, with when it was created, started, ready and
 * removed as lamps on a shared time axis, and a dashed line where the tests ended. Every lane is
 * also one sentence for screen readers.
 */
export function Swimlane({ session, containers, now }: { session: Pick<SessionView, "started" | "ended" | "lastSeen">; containers: TestContainer[]; now: number }) {
  const t = useT();
  const { from, to, lanes } = layOut(containers, session, now);
  const length = to - from;
  // Where the tests ended, when Ryuk's clean-up or a removal came after.
  const end = session.ended != null && session.ended < to - length / 100 ? ((session.ended - from) / length) * 100 : null;
  return (
    <div className="swimlane">
      <div className="swimlane-axis" aria-hidden="true">
        <span className="lane-name" />
        <span className="lane-track">
          {ticks(length).map((tick) => (
            <span key={tick.at} className="swimlane-tick" style={{ "--x": `${tick.x}%` } as CSSProperties}>
              {tick.label}
            </span>
          ))}
        </span>
      </div>
      <ol className="swimlane-lanes" aria-label={end != null ? t("testSwimlane.lanes.labelEnded", "Containers over {{span}}; the tests ended at {{ended}}", { span: formatSpan(length), ended: formatSpan((session.ended ?? from) - from) }) : t("testSwimlane.lanes.label", "Containers over {{span}}", { span: formatSpan(length) })}>
        {lanes.map((lane) => (
          <LaneRow key={lane.container.id} lane={lane} from={from} end={end} />
        ))}
      </ol>
      <ul className="swimlane-legend" aria-label={t("testSwimlane.legend.label", "What the marks mean")}>
        {(["created", "started", "ready", "exited", "removed"] as const).map((kind) => {
          const spec = MARKS[kind];
          const Icon = spec.icon;
          const words = { created: t("testSwimlane.legend.created", "Created"), started: t("testSwimlane.legend.started", "Started"), ready: t("testSwimlane.legend.ready", "Healthy or ready"), exited: t("testSwimlane.legend.exited", "Stopped"), removed: t("testSwimlane.legend.removed", "Removed") }[kind];
          return (
            <li key={kind} className="lamp" data-tone={spec.tone}>
              <Icon className="lamp-icon" size={12} strokeWidth={2.5} fill={spec.filled ? "currentColor" : "none"} aria-hidden="true" />
              <span>{words}</span>
            </li>
          );
        })}
        <li className="swimlane-legend-band">
          <span className="lane-stretch-key" data-kind="starting" aria-hidden="true" />
          <span>{t("testSwimlane.legend.starting", "Starting up")}</span>
        </li>
        {end != null && (
          <li className="swimlane-legend-band">
            <span className="lane-end-key" aria-hidden="true" />
            <span>{t("testSwimlane.legend.ended", "The tests ended")}</span>
          </li>
        )}
      </ul>
    </div>
  );
}
