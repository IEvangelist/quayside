import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowRight, Eye, FilePlus, TriangleExclamationPoint, X } from "lucide-react";
import { useId, useState } from "react";
import { Link, ToggleButton } from "react-aria-components";
import { api, type AppModel, type ProposedWatchRule, type WatchEvent, type WatchStatus } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useActiveKind } from "../lib/engine";
import { T, useT } from "../lib/i18n";
import { formatLocale } from "../lib/locale";
import { useUi } from "../lib/ui";
import { eventLamp, formatTook, hasWatchRules, isWatching, setWatching, shownPath, WATCH_ACTION_LABEL } from "../lib/watch";
import { Snippet } from "./Snippet";
import { Section } from "./Section";
import { Lamp } from "./status";
import { Banner, Button, EmptyState, IconButton, SkeletonRows } from "./ui";

/** Every watch session on the engine. Watch events keep it fresh; there's nothing to poll. */
export function useWatchStatus(name: string) {
  const engine = useActiveKind();
  const query = useQuery({ queryKey: [engine, "watch"], queryFn: () => api.watchList(engine), staleTime: 30_000 });
  return query.data?.find((s) => s.app === name) ?? null;
}

/** Turns watching on and off, with failures said plainly. */
function useWatchToggle(app: Pick<AppModel, "name" | "file">) {
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  const [pending, setPending] = useState(false);
  const set = async (on: boolean) => {
    setPending(true);
    try {
      await setWatching(engine, app, on, { notify, queryClient });
    } finally {
      setPending(false);
    }
  };
  return { set, pending };
}

/** The app header's Watch toggle, shown when the app has watch rules. */
export function WatchToggle({ app, status }: { app: AppModel; status: WatchStatus | null }) {
  const t = useT();
  const toggle = useWatchToggle(app);
  const described = useId();
  const on = isWatching(status);
  const canStart = app.running > 0 && !!app.file;
  return (
    <ToggleButton
      className="btn"
      isSelected={on}
      isDisabled={toggle.pending || (!on && !canStart)}
      onChange={(next) => void toggle.set(next)}
      aria-describedby={described}
    >
      <Eye size={16} aria-hidden="true" />
      {t("watchParts.toggle.label", "Watch")}
      <span id={described} hidden>
        {on
          ? t("watchParts.toggle.on", "Copying your edits into {{app}} as you save.", { app: app.name })
          : canStart
            ? t("watchParts.toggle.off", "Copy your edits into {{app}} as you save.", { app: app.name })
            : t("watchParts.toggle.notRunning", "Start {{app}} to watch it.", { app: app.name })}
      </span>
    </ToggleButton>
  );
}

function clock(ms: number) {
  return new Date(ms).toLocaleTimeString(formatLocale(), { hour: "2-digit", minute: "2-digit", second: "2-digit" });
}

function EventRow({ event }: { event: WatchEvent }) {
  const t = useT();
  const lamp = eventLamp(event.kind);
  const took = formatTook(event.tookMs);
  return (
    <li className="watch-event" data-tone={lamp.tone}>
      <time className="watch-event-time mono" dateTime={new Date(event.atMs).toISOString()}>
        {clock(event.atMs)}
      </time>
      <span className="watch-event-lamp">
        <Lamp spec={lamp} hideLabel />
      </span>
      <div className="watch-event-body">
        <p className="watch-event-message">
          {event.message}
          {took && <span className="watch-event-took"> {t("watchParts.event.took", "in {{took}}", { took })}</span>}
        </p>
        {event.files.length > 0 && (
          <p className="watch-event-files mono" translate="no">
            {event.files.join(", ")}
            {event.moreFiles > 0 && <span className="subtle"> {t("watchParts.event.moreFiles", { one: "and {{count}} more", other: "and {{count}} mores" }, { count: event.moreFiles })}</span>}
          </p>
        )}
        {event.detail && <p className="watch-event-detail">{event.detail}</p>}
      </div>
      {event.jobId && (event.kind === "rebuilding" || event.kind === "rebuilt" || event.kind === "failed") && (
        <Link className="watch-event-link" href={`/builds/${encodeURIComponent(event.jobId)}`}>
          {t("watchParts.event.viewBuild", "View Build")}
        </Link>
      )}
    </li>
  );
}

function RuleRow({ service, action, path, target, ignore, dir }: { service: string; action: ProposedWatchRule["action"]; path: string; target: string | null; ignore: string[]; dir?: string | null }) {
  const t = useT();
  const shown = dir === undefined ? path : shownPath(path, dir);
  return (
    <li className="watch-rule">
      <span className="watch-rule-service mono" translate="no">
        {service}
      </span>
      <span className="watch-rule-action">{WATCH_ACTION_LABEL[action]}</span>
      <span className="watch-rule-path mono" translate="no" title={path}>
        {shown}
        {target && (
          <>
            <ArrowRight size={12} aria-label={t("watchParts.rule.to", "to")} className="watch-rule-arrow" />
            {target}
          </>
        )}
      </span>
      {ignore.length > 0 && (
        <span className="watch-rule-ignore subtle" title={ignore.join("\n")}>
          {ignore.length === 1 ? (
            <T id="watchParts.rule.skipsOne" message="Skips {{pattern}}" values={{ pattern: <span className="mono">{ignore[0]}</span> }} />
          ) : (
            t("watchParts.rule.skips", { one: "Skips {{count}} pattern", other: "Skips {{count}} patterns" }, { count: ignore.length })
          )}
        </span>
      )}
    </li>
  );
}

/** "Add Watch Rules": what Quayside suggests for each service built from source, to copy or add. */
function Proposal({ app, onClose }: { app: AppModel; onClose: () => void }) {
  const t = useT();
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  const { confirm } = useUi();
  const [adding, setAdding] = useState(false);
  const query = useQuery({ queryKey: ["watch-proposal", app.file], queryFn: () => api.watchProposal(app.file!), enabled: !!app.file, staleTime: 0, retry: false });
  const fileName = app.file?.split(/[\\/]/).pop() ?? "compose.yaml";

  if (query.error) {
    return (
      <Banner tone="danger" icon={TriangleExclamationPoint} title={t("watchParts.proposal.failed", "Quayside couldn't suggest rules")}>
        {query.error.message}
      </Banner>
    );
  }
  const proposal = query.data;
  if (!proposal) return <SkeletonRows rows={3} label={t("watchParts.proposal.loading", "Reading the Dockerfiles")} />;

  const add = async () => {
    const names = proposal.services.map((s) => s.name);
    const ok = await confirm({
      title: t("watchParts.proposal.confirm.title", "Add watch rules to {{file}}?", { file: fileName }),
      body: t("watchParts.proposal.confirm.body", "Quayside adds a develop: section to the end of {{services}}, indented to match. Everything else in the file, comments included, stays as it is.", { services: names.join(", ") }),
      confirmLabel: t("watchParts.proposal.confirm.action", "Add Rules"),
      tone: "primary",
    });
    if (!ok) return;
    setAdding(true);
    try {
      await api.watchApply(proposal.file, proposal.hash);
      notify({ tone: "ok", title: t("watchParts.proposal.added", "Added watch rules to {{file}}", { file: fileName }), description: t("watchParts.proposal.addedHint", "Turn on Watch to start following them.") }, "success");
      await Promise.all([queryClient.invalidateQueries({ queryKey: [engine, "apps"] }), queryClient.invalidateQueries({ queryKey: ["compose", app.file] })]);
      onClose();
    } catch (e) {
      notify({ tone: "danger", title: t("watchParts.proposal.addFailed", "Couldn't add the watch rules"), description: (e as { message: string }).message }, "failure");
      void query.refetch();
    } finally {
      setAdding(false);
    }
  };

  return (
    <Section
      id="watch-proposal"
      title={t("watchParts.proposal.title", "Suggested Rules")}
      actions={<IconButton size="sm" icon={X} label={t("watchParts.proposal.close", "Close suggested rules")} tooltip={t("watchParts.proposal.closeTip", "Close")} onPress={onClose} />}
    >
      <div className="watch-stack">
        {proposal.services.length === 0 ? (
          <p className="summary-empty">
            {t("watchParts.proposal.none", "None of {{app}}'s services is built from source, so there's nothing to copy in or rebuild. Watch rules need a service with a build: section.", { app: app.name })}
          </p>
        ) : (
          <>
            <p className="summary-empty">
              {t(
                "watchParts.proposal.lede",
                "From each Dockerfile: dependency files and the Dockerfile rebuild the image, and what it copies into the container is copied in again as you save. Check the paths, then add them to {{file}} or copy them in yourself.",
                { file: fileName },
              )}
            </p>
            {proposal.services.map((s) => (
              <div key={s.name} className="watch-proposal">
                <ul className="watch-rules">
                  {s.rules.map((r) => (
                    <RuleRow key={`${r.action}:${r.path}`} service={s.name} action={r.action} path={r.path} target={r.target} ignore={r.ignore} />
                  ))}
                </ul>
                <ul className="watch-why">
                  {s.rules.map((r) => (
                    <li key={`${r.action}:${r.path}`}>{r.why}</li>
                  ))}
                </ul>
                <Snippet text={s.snippet} lang="yaml" label={t("watchParts.proposal.copy", "Copy {{service}}'s develop section", { service: s.name })} />
                <p className="watch-proposal-where subtle">
                  {s.afterLine
                    ? t("watchParts.proposal.after", "Goes under {{service}}, after line {{line}} of {{file}}.", { service: s.name, line: String(s.afterLine), file: fileName })
                    : t("watchParts.proposal.paste", "Paste it under {{service}} in {{file}}, level with its other settings.", { service: s.name, file: fileName })}
                </p>
              </div>
            ))}
            <div className="watch-proposal-actions">
              {proposal.canApply ? (
                <Button variant="primary" icon={FilePlus} isPending={adding} onPress={() => void add()}>
                  {t("watchParts.proposal.add", "Add to {{file}}", { file: fileName })}
                </Button>
              ) : (
                <p className="summary-empty">
                  {proposal.blocked} {t("watchParts.proposal.copyInstead", "Copy the sections into the file instead.")}
                </p>
              )}
            </div>
          </>
        )}
      </div>
    </Section>
  );
}

/** The app's Watch tab: its rules, what's happened since watching started, or how to add rules. */
export function WatchPanel({ app, status }: { app: AppModel; status: WatchStatus | null }) {
  const t = useT();
  const [proposing, setProposing] = useState(false);
  const toggle = useWatchToggle(app);
  const spec = app.watch;
  const on = isWatching(status);

  if (!app.file) {
    return (
      <EmptyState title={t("watchParts.panel.noFile.title", "Nothing to watch yet")}>
        {t("watchParts.panel.noFile.body", "Watch follows the develop.watch rules in an app's compose file. Open {{app}}'s compose file to see them.", { app: app.name })}
      </EmptyState>
    );
  }

  const issues = spec.issues.length > 0 && (
    <Banner tone="warn" icon={TriangleExclamationPoint} title={t("watchParts.panel.issues", { one: "Quayside skips {{count}} watch rule", other: "Quayside skips {{count}} watch rules" }, { count: spec.issues.length })}>
      <ul className="app-warnings">
        {spec.issues.map((w) => (
          <li key={w}>{w}</li>
        ))}
      </ul>
    </Banner>
  );

  if (!hasWatchRules(spec)) {
    return (
      <div className="summary">
        {issues}
        {proposing ? (
          <Proposal app={app} onClose={() => setProposing(false)} />
        ) : (
          <EmptyState
            title={t("watchParts.panel.noRules.title", "No watch rules yet")}
            actions={
              <Button variant="primary" icon={FilePlus} onPress={() => setProposing(true)}>
                {t("watchParts.panel.noRules.add", "Add Watch Rules")}
              </Button>
            }
          >
            {t(
              "watchParts.panel.noRules.body",
              "With develop.watch rules in the compose file, Quayside copies your edits into the running containers as you save, restarts them when code needs reloading, and rebuilds the image when dependencies change. The rules are the same ones docker compose watch reads.",
            )}
          </EmptyState>
        )}
      </div>
    );
  }

  const rules = spec.workloads.flatMap((w) => w.rules.map((r, i) => ({ key: `${w.name}:${i}`, service: w.name, ...r })));
  const events = status?.events ?? [];
  return (
    <div className="summary">
      {issues}
      {!on && (
        <Banner
          tone="info"
          icon={Eye}
          title={status?.stoppedReason ? t("watchParts.panel.stopped", "Stopped watching: {{reason}}", { reason: status.stoppedReason }) : t("watchParts.panel.notWatching", "Not watching")}
          actions={
            app.running > 0 && (
              <Button size="sm" isPending={toggle.pending} onPress={() => void toggle.set(true)}>
                {t("watchParts.panel.start", "Start Watching")}
              </Button>
            )
          }
        >
          {app.running > 0
            ? t("watchParts.panel.offRunning", "Turn on Watch to copy your edits into {{app}} as you save. Quayside remembers, and watches again whenever you start the app here.", { app: app.name })
            : t("watchParts.panel.offStopped", "Start {{app}}, then turn on Watch to copy your edits into it as you save.", { app: app.name })}
        </Banner>
      )}
      <Section id="watch-rules" title={t("watchParts.panel.rules", "Rules")} count={rules.length}>
        <ul className="watch-rules">
          {rules.map((r) => (
            <RuleRow key={r.key} service={r.service} action={r.action} path={r.path} target={r.target} ignore={r.ignore} dir={app.dir} />
          ))}
        </ul>
      </Section>
      <Section id="watch-events" title={t("watchParts.panel.changes", "Changes")} count={events.length || undefined}>
        {events.length === 0 ? (
          <p className="summary-empty" role="status">
            {on
              ? t("watchParts.panel.noEvents", "Nothing has changed yet. Save a file under one of the paths above and it shows here.")
              : t("watchParts.panel.noEventsOff", "What Watch copies, restarts and rebuilds shows here.")}
          </p>
        ) : (
          <ol className="watch-events" aria-label={t("watchParts.panel.events", "What Watch did in {{app}}, newest first", { app: app.name })} aria-live="polite" aria-relevant="additions">
            {events.map((e) => (
              <EventRow key={e.id} event={e} />
            ))}
          </ol>
        )}
      </Section>
    </div>
  );
}
