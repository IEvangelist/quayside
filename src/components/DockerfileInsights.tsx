import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Ban, ChevronRight, CircleCheck, CircleX, CornerDownRight, Download, ExternalLink, Info, Lightbulb, ListChecks, Pin, RefreshCw, ScanSearch, ShieldCheck, Square, Timer, TriangleExclamationPoint, Wand } from "lucide-react";
import { useId, useMemo, useState, useSyncExternalStore, type ReactNode } from "react";
import { Link, Button as RowButton } from "react-aria-components";
import { api, engineNames, supportOf, type EngineErrorPayload, type EngineKind, type Image } from "../lib/api";
import { useActivity } from "../lib/activity";
import { baseFixId, type DockerfileCheck, type DockerfileFinding } from "../lib/craft";
import { agreeing, formatStepTime, insightsApi, mapSteps, slowSteps, useLastBuild, type BuildCheck, type Lifecycle, type Validation } from "../lib/dockerfileInsights";
import { useEngine } from "../lib/engine";
import { formatDate, formatRelative } from "../lib/format";
import { T, useT, type Translate } from "../lib/i18n";
import { formatList } from "../lib/lists";
import { Collapsible } from "./DetailFocus";
import { CopyButton } from "./DetailLayout";
import { BaseAdvicePanel, severityLamps } from "./DockerfileChecks";
import { severityCounts } from "./dockerfileEditor/FindingsPanel";
import { SCANNERS, SeverityCounts, scanRuns, scannedWith, useScanners, useSecurityActions } from "./Security";
import { Lamp, type LampSpec } from "./status";
import { Banner, Button, SkeletonRows } from "./ui";

/**
 * The Dockerfile editor's Optimize, Security and Validate panels (docs/specs/dockerfile-editor.md,
 * "Validate, optimize, secure"). The workbench shows each as a tab in the panel under the editor.
 */
export interface InsightProps {
  /** The latest check of the editor's text. */
  check: DockerfileCheck;
  /** The editor's text now. */
  text: string;
  engine: EngineKind | null;
  /** Moves the editor's cursor to a line and focuses the editor. */
  onJump: (line: number) => void;
  /** Applies fixes (finding ids or `base:` ids) to the editor's text. */
  onFix: (fixes: string[]) => void;
}

/** The counts the tabs show. */
export function insightCounts(check: DockerfileCheck): { optimize: number; security: number } {
  let optimize = 0;
  let security = 0;
  for (const f of check.findings) {
    if (f.category === "security") security++;
    else if (f.category === "cache" || f.category === "size") optimize++;
  }
  return { optimize, security };
}

const RANK = { problem: 0, warning: 1, note: 2 } as const;

/** The image the final stage starts from, following earlier stages, and its FROM line. */
export function finalBase(check: Pick<DockerfileCheck, "stages">): { image: string; line: number } | null {
  let at = check.stages.find((s) => s.isFinal);
  while (at && at.fromStage != null) at = check.stages[at.fromStage];
  return at?.image ? { image: at.image, line: at.line } : null;
}

// ───────────── Findings ─────────────

function JumpButton({ line, label, onJump }: { line: number; label: string; onJump: (line: number) => void }) {
  const t = useT();
  const text = t("dockerfileInsights.jump.line", "Line {{line}}", { line });
  return (
    <Button size="sm" variant="quiet" icon={CornerDownRight} aria-label={t("dockerfileInsights.jump.label", "Line {{line}}: {{what}}", { line, what: label })} onPress={() => onJump(line)}>
      {text}
    </Button>
  );
}

/**
 * One line a finding or a warning takes in the short panel: its lamp and title, which open what it is
 * and how to fix it, then where it is and its fix at the end of the line.
 */
function InsightRow({ severity, title, mono, tag, jump, fix, children }: { severity: keyof ReturnType<typeof severityLamps>; title: string; mono?: boolean; tag?: ReactNode; jump: ReactNode; fix?: ReactNode; children: ReactNode }) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const bodyId = useId();
  return (
    <li className="dfi-row" data-severity={severity} data-open={open || undefined}>
      <RowButton className="dfi-row-toggle" aria-expanded={open} aria-controls={bodyId} onPress={() => setOpen((was) => !was)}>
        <ChevronRight className="dfi-row-chevron" size={14} aria-hidden="true" />
        <Lamp spec={severityLamps(t)[severity]} hideLabel />
        <span className={mono ? "dfi-row-title mono" : "dfi-row-title"} title={title} translate={mono ? "no" : undefined}>
          {title}
        </span>
        {tag}
      </RowButton>
      <span className="dfi-row-jump">{jump}</span>
      {fix && <span className="dfi-row-fix">{fix}</span>}
      <div id={bodyId} className="dfi-row-body">
        <Collapsible collapsed={!open}>
          <div className="dfi-row-text">{children}</div>
        </Collapsible>
      </div>
    </li>
  );
}

function InsightFinding({ finding, onJump, onFix }: { finding: DockerfileFinding; onJump: (line: number) => void; onFix: (fixes: string[]) => void }) {
  const t = useT();
  return (
    <InsightRow
      severity={finding.severity}
      title={finding.title}
      jump={<JumpButton line={finding.line} label={finding.title} onJump={onJump} />}
      fix={
        finding.fixable && (
          <Button size="sm" icon={Wand} aria-label={t("dockerfileInsights.finding.fixThat", "Fix: {{title}}", { title: finding.title })} onPress={() => onFix([finding.id])}>
            {t("dockerfileInsights.finding.fix", "Fix")}
          </Button>
        )
      }
    >
      <p>{finding.detail}</p>
      <p>
        <strong>{`${t("dockerfileInsights.finding.fixLabel", "Fix:")} `}</strong>
        {finding.fix}
      </p>
      {finding.snippet && (
        <div className="df-snippet">
          <pre className="mono" translate="no">
            {finding.snippet}
          </pre>
          <CopyButton value={finding.snippet} label={t("dockerfileInsights.finding.copySnippet", "Copy the snippet")} copied={t("dockerfileInsights.finding.copiedSnippet", "Copied the snippet")} />
        </div>
      )}
      <span className="dfi-row-rule subtle mono" translate="no">
        {finding.rule}
      </span>
    </InsightRow>
  );
}

function FindingGroup({ title, findings, onJump, onFix }: { title: string; findings: DockerfileFinding[]; onJump: (line: number) => void; onFix: (fixes: string[]) => void }) {
  if (findings.length === 0) return null;
  const sorted = [...findings].sort((a, b) => RANK[a.severity] - RANK[b.severity] || a.line - b.line);
  return (
    <section className="dfi-group" aria-label={title}>
      <h2 className="df-category-title">
        {title} <span className="subtle num">{findings.length}</span>
      </h2>
      <ul className="dfi-rows">
        {sorted.map((f) => (
          <InsightFinding key={f.id} finding={f} onJump={onJump} onFix={onFix} />
        ))}
      </ul>
    </section>
  );
}

/** A line saying what a group of findings comes to, with a button to review the fixes Quayside can make when there are several. */
function FixAllBar({ summary, fixable, onFix }: { summary: string; fixable: DockerfileFinding[]; onFix: (fixes: string[]) => void }) {
  const t = useT();
  return (
    <div className="dfi-bar">
      <span className="dfi-summary" role="status">
        {summary}
      </span>
      {fixable.length > 1 && (
        <Button size="sm" icon={Wand} onPress={() => onFix(fixable.map((f) => f.id))}>
          {t("dockerfileInsights.reviewFixes", { one: "Review {{count}} Fix…", other: "Review {{count}} Fixes…" }, { count: fixable.length })}
        </Button>
      )}
    </div>
  );
}

// ───────────── Optimize ─────────────

export function OptimizePanel({ check, text, onJump, onFix }: InsightProps) {
  const t = useT();
  const cache = check.findings.filter((f) => f.category === "cache");
  const size = check.findings.filter((f) => f.category === "size");
  const fixable = [...cache, ...size].filter((f) => f.fixable);
  const base = finalBase(check);
  const total = cache.length + size.length;
  return (
    <div className="dfi dfi-split">
      <div className="dfi-main">
        {total === 0 ? (
          <Banner tone="ok" icon={Lightbulb} title={t("dockerfileInsights.optimize.none.title", "Nothing to optimize")}>
            {t("dockerfileInsights.optimize.none.body", "Quayside's checks found nothing that slows builds down or makes the image bigger than it needs to be.")}
          </Banner>
        ) : (
          <>
            <FixAllBar
              summary={t("dockerfileInsights.optimize.summary", { one: "{{count}} way to build faster or ship a smaller image", other: "{{count}} ways to build faster or ship a smaller image" }, { count: total })}
              fixable={fixable}
              onFix={onFix}
            />
            <FindingGroup title={t("dockerfileInsights.category.cache", "Build cache")} findings={cache} onJump={onJump} onFix={onFix} />
            <FindingGroup title={t("dockerfileInsights.category.size", "Image size")} findings={size} onJump={onJump} onFix={onFix} />
          </>
        )}
      </div>
      <div className="dfi-aside">
        <LastBuild path={check.path} text={text} onJump={onJump} />
        <section className="dfi-group" aria-labelledby="dfi-smaller">
          <h2 id="dfi-smaller" className="df-category-title">
            {t("dockerfileInsights.optimize.smaller", "Smaller base images")}
          </h2>
          {base ? (
            <BaseAdvicePanel image={base.image} line={base.line} onUse={(id) => onFix([id])} />
          ) : (
            <p className="subtle">{t("dockerfileInsights.base.none", "The final image doesn't start from a registry image Quayside can look up: it's scratch, a variable or another stage.")}</p>
          )}
        </section>
      </div>
    </div>
  );
}

/** How long each step took in the Dockerfile's last build, slowest first, with where it is now. */
function LastBuild({ path, text, onJump }: { path: string; text: string; onJump: (line: number) => void }) {
  const t = useT();
  const { build, isPending } = useLastBuild(path);
  const mapped = useMemo(() => (build ? mapSteps(text, build) : []), [build, text]);
  const slow = useMemo(() => slowSteps(mapped), [mapped]);
  const heading = (
    <h2 id="dfi-last-build" className="df-category-title">
      {t("dockerfileInsights.build.title", "Last build")}
    </h2>
  );
  if (isPending) {
    return (
      <section className="dfi-group" aria-labelledby="dfi-last-build">
        {heading}
        <SkeletonRows rows={3} label={t("dockerfileInsights.build.reading", "Reading the build history")} />
      </section>
    );
  }
  if (!build) {
    return (
      <section className="dfi-group" aria-labelledby="dfi-last-build">
        {heading}
        <p className="subtle">{t("dockerfileInsights.build.none", "No build of this Dockerfile yet. After one, this shows how long each step took, and the editor shows it at the end of the line that ran it.")}</p>
      </section>
    );
  }
  const ran = mapped.filter((s) => s.step.status === "done" && s.ms != null).sort((a, b) => (b.ms ?? 0) - (a.ms ?? 0));
  const longest = ran[0]?.ms ?? 0;
  const cached = mapped.filter((s) => s.step.status === "cached").length;
  const failed = build.status === "failed";
  const lamp: LampSpec = failed
    ? { tone: "danger", label: t("dockerfileInsights.build.failed", "Failed"), icon: CircleX }
    : build.status === "succeeded"
      ? { tone: "ok", label: t("dockerfileInsights.build.succeeded", "Succeeded"), icon: CircleCheck }
      : { tone: "idle", label: t("dockerfileInsights.build.stopped", "Stopped"), icon: Square };
  const elapsed = Math.max(0, (build.finishedMs ?? build.startedMs) - build.startedMs);
  return (
    <section className="dfi-group" aria-labelledby="dfi-last-build">
      {heading}
      <div className="dfi-build-head">
        <Lamp spec={lamp} />
        <span className="subtle" title={formatDate((build.finishedMs ?? build.startedMs) / 1000)}>
          {formatList(
            [
              t("dockerfileInsights.build.when", "{{when}} on {{engine}}", { when: formatRelative((build.finishedMs ?? build.startedMs) / 1000), engine: engineNames[build.engine] }),
              formatStepTime(elapsed),
              t("dockerfileInsights.build.cached", { one: "{{cached}} of {{count}} step from the cache", other: "{{cached}} of {{count}} steps from the cache" }, { cached, count: mapped.length }),
            ],
            "unit",
          )}
        </span>
        <Link className="link dfi-link" href={`/builds/${build.id}`}>
          {t("dockerfileInsights.build.open", "Open Build")}
        </Link>
      </div>
      {ran.length === 0 ? (
        <p className="subtle">{t("dockerfileInsights.build.allCached", "Every step came from the build cache.")}</p>
      ) : (
        <ol className="dfi-steps" aria-label={t("dockerfileInsights.build.slowest", "Slowest steps")}>
          {ran.slice(0, 6).map(({ step, line, ms }) => (
            <li key={`${step.stage ?? ""}-${step.index}-${step.instruction}`} className="dfi-step" data-slow={slow.has(step) || undefined}>
              <span className="dfi-step-text mono truncate" translate="no" title={step.instruction}>
                {step.instruction}
              </span>
              <span className="dfi-step-track" aria-hidden="true">
                <span className="dfi-step-fill" style={{ inlineSize: `${Math.max(2, Math.round(((ms ?? 0) / Math.max(longest, 1)) * 100))}%` }} />
              </span>
              <span className="dfi-step-time num">{formatStepTime(ms ?? 0)}</span>
              {line != null ? (
                <JumpButton line={line} label={step.instruction} onJump={onJump} />
              ) : (
                <span className="subtle dfi-step-gone" title={t("dockerfileInsights.build.changedTitle", "This line isn't in the editor as it was built.")}>
                  {t("dockerfileInsights.build.changed", "Changed")}
                </span>
              )}
            </li>
          ))}
        </ol>
      )}
    </section>
  );
}

// ───────────── Security ─────────────

export function SecurityPanel({ check, engine, onJump, onFix }: InsightProps) {
  const t = useT();
  const findings = check.findings.filter((f) => f.category === "security");
  const fixable = findings.filter((f) => f.fixable);
  const base = finalBase(check);
  return (
    <div className="dfi dfi-split">
      <div className="dfi-main">
        {findings.length === 0 ? (
          <Banner tone="ok" icon={ShieldCheck} title={t("dockerfileInsights.security.none.title", "No security findings")}>
            {t("dockerfileInsights.security.none.body", "Quayside's checks found no secrets, keys, unchecked downloads or risky steps in this Dockerfile.")}
          </Banner>
        ) : (
          <>
            <FixAllBar summary={severityCounts(t, findings)} fixable={fixable} onFix={onFix} />
            <FindingGroup title={t("dockerfileInsights.category.security", "Security")} findings={findings} onJump={onJump} onFix={onFix} />
          </>
        )}
      </div>
      <div className="dfi-aside">
        <section className="dfi-group" aria-labelledby="dfi-base">
          <h2 id="dfi-base" className="df-category-title">
            {t("dockerfileInsights.base.title", "Base image")}
          </h2>
          {base ? (
            <BaseSecurity image={base.image} line={base.line} check={check} engine={engine} onFix={onFix} />
          ) : (
            <p className="subtle">{t("dockerfileInsights.base.none", "The final image doesn't start from a registry image Quayside can look up: it's scratch, a variable or another stage.")}</p>
          )}
        </section>
      </div>
    </div>
  );
}

/** Today as endoflife.date writes days, to tell a Debian release in LTS from one still in regular support. */
const today = () => new Date().toISOString().slice(0, 10);

function lifecycleLamp(t: Translate, part: Lifecycle): { spec: LampSpec; text: string } {
  if (part.ended)
    return { spec: { tone: "danger", label: t("dockerfileInsights.eol.ended", "Ended"), icon: CircleX }, text: t("dockerfileInsights.eol.endedText", "{{release}}: security fixes ended on {{until}}", { release: part.release, until: part.until ?? "" }) };
  if (part.regularUntil && part.regularUntil < today())
    return { spec: { tone: "warn", label: t("dockerfileInsights.eol.lts", "LTS only"), icon: TriangleExclamationPoint }, text: t("dockerfileInsights.eol.ltsText", "{{release}}: only Debian LTS fixes it, until {{until}}", { release: part.release, until: part.until ?? "" }) };
  return {
    spec: { tone: "ok", label: t("dockerfileInsights.eol.supported", "Supported"), icon: CircleCheck },
    text: part.until ? t("dockerfileInsights.eol.supportedText", "{{release}}: security fixes until {{until}}", { release: part.release, until: part.until }) : t("dockerfileInsights.eol.supportedOpen", "{{release}}: supported, with no end announced yet", { release: part.release }),
  };
}

function BaseSecurity({ image, line, check, engine, onFix }: { image: string; line: number; check: DockerfileCheck; engine: EngineKind | null; onFix: (fixes: string[]) => void }) {
  const t = useT();
  const lifecycle = useQuery({ queryKey: ["craft", "lifecycle", image], queryFn: () => insightsApi.lifecycle(image), staleTime: Infinity, retry: false });
  const eol = check.findings.find((f) => f.rule === "base-end-of-life" && f.line === line);
  const pinned = image.includes("@sha256:");
  const pin = useMutation({
    mutationFn: () => api.registryTagDetails(image),
    onSuccess: (details) => onFix([baseFixId(line, `${image}@${details.digest}`)]),
  });
  return (
    <div className="dfi-base">
      <p className="dfi-base-image mono truncate" translate="no" title={image}>
        {image}
      </p>
      <ul className="dfi-facts" aria-label={t("dockerfileInsights.base.facts", "What Quayside knows about {{image}}", { image })}>
        {lifecycle.isPending ? (
          <li className="subtle">{t("dockerfileInsights.eol.reading", "Reading when its support ends…")}</li>
        ) : lifecycle.data?.parts.length ? (
          lifecycle.data.parts.map((part) => {
            const { spec, text } = lifecycleLamp(t, part);
            return (
              <li key={part.release} className="dfi-fact">
                <Lamp spec={spec} />
                <span>{text}</span>
              </li>
            );
          })
        ) : (
          <li className="dfi-fact">
            <Lamp spec={{ tone: "idle", label: t("dockerfileInsights.eol.unknown", "Not tracked"), icon: Info }} />
            <span className="subtle">{t("dockerfileInsights.eol.notCovered", "Quayside's end-of-life table doesn't cover this image.")}</span>
          </li>
        )}
        <li className="dfi-fact">
          {pinned ? (
            <>
              <Lamp spec={{ tone: "ok", label: t("dockerfileInsights.pin.pinned", "Pinned"), icon: Pin }} />
              <span>{t("dockerfileInsights.pin.pinnedText", "Pinned to a digest, so every build gets the same image")}</span>
            </>
          ) : (
            <>
              <Lamp spec={{ tone: "idle", label: t("dockerfileInsights.pin.notPinned", "Not pinned"), icon: Pin }} />
              <span>{t("dockerfileInsights.pin.notPinnedText", "The tag can move to a different image between builds")}</span>
              <Button size="sm" icon={Pin} isPending={pin.isPending} onPress={() => pin.mutate()}>
                {t("dockerfileInsights.pin.action", "Pin to Digest")}
              </Button>
            </>
          )}
        </li>
      </ul>
      {pin.error && (
        <p className="dfi-error" role="alert">
          {t("dockerfileInsights.pin.failed", "Couldn't look up the digest: {{message}}", { message: (pin.error as unknown as EngineErrorPayload).message ?? String(pin.error) })}
        </p>
      )}
      {eol && (
        <div className="dfi-eol-fix">
          <p>{eol.fix}</p>
          {eol.fixable && (
            <Button size="sm" icon={Wand} aria-label={t("dockerfileInsights.finding.fixThat", "Fix: {{title}}", { title: eol.title })} onPress={() => onFix([eol.id])}>
              {t("dockerfileInsights.finding.fix", "Fix")}
            </Button>
          )}
        </div>
      )}
      {lifecycle.data && <p className="dfi-source subtle">{t("dockerfileInsights.eol.source", "End-of-life dates from endoflife.date, as of {{date}}.", { date: lifecycle.data.taken })}</p>}
      {engine ? (
        <BaseVulnerabilities image={image} engine={engine} />
      ) : (
        <p className="subtle">{t("dockerfileInsights.scan.noEngine", "Choose an engine to scan the base image for vulnerabilities.")}</p>
      )}
    </div>
  );
}

/** `node:22` and `docker.io/library/node:22` are the same image on the engine. */
const plainReference = (r: string) => r.replace(/^(docker\.io\/)?(library\/)?/, "").replace(/@sha256:[0-9a-f]+$/, "");

function onEngine(images: readonly Image[], reference: string) {
  const want = plainReference(reference);
  const tagged = want.includes(":") || want.includes("@") ? want : `${want}:latest`;
  return images.some((i) => i.repository && `${plainReference(i.repository)}:${i.tag ?? "latest"}` === tagged);
}

function BaseVulnerabilities({ image, engine }: { image: string; engine: EngineKind }) {
  const t = useT();
  const queryClient = useQueryClient();
  const scanners = useScanners();
  const report = useQuery({ queryKey: [engine, "security", image], queryFn: () => api.securityReport(engine, image), staleTime: Infinity, refetchOnWindowFocus: false });
  const { scan, scanning, install } = useSecurityActions();
  const { pull } = useActivity();
  const pulling = useMutation({
    mutationFn: async () => {
      const images = await queryClient.ensureQueryData({ queryKey: [engine, "images"], queryFn: () => api.images(engine) });
      // Scanning exports the image from the engine, so it has to be there first.
      if (!onEngine(images, image) && !(await pull(engine, image))) return;
      scan(image);
    },
  });
  const busy = scanning(image) || pulling.isPending;
  // i18n-ignore: a user-agent token
  const isWindows = navigator.userAgent.includes("Windows");
  if (scanners.isPending || report.isPending) return <SkeletonRows rows={1} label={t("dockerfileInsights.scan.reading", "Reading the last scan")} />;
  if (!scanners.data?.length) {
    return (
      <div className="dfi-scan">
        <p>{t("dockerfileInsights.scan.needsScanner", "Scanning for vulnerabilities needs Trivy or Grype, free scanners that run on this computer.")}</p>
        {isWindows ? (
          <Button size="sm" icon={Download} onPress={() => void install("trivy")}>
            {t("dockerfileInsights.scan.get", "Get {{name}}", { name: SCANNERS.trivy.name })}
          </Button>
        ) : (
          <Button size="sm" icon={ExternalLink} onPress={() => void openUrl(SCANNERS.trivy.docs)}>
            {t("dockerfileInsights.scan.howToInstall", "How to Install {{name}}", { name: SCANNERS.trivy.name })}
          </Button>
        )}
      </div>
    );
  }
  const r = report.data;
  if (!r) {
    return (
      <div className="dfi-scan">
        <p>{t("dockerfileInsights.scan.notScanned", "Not scanned yet. Scan pulls the image first when this engine doesn't have it.")}</p>
        <Button size="sm" icon={ScanSearch} isPending={busy} onPress={() => pulling.mutate()}>
          {t("dockerfileInsights.scan.scan", "Scan Base Image")}
        </Button>
      </div>
    );
  }
  return (
    <div className="dfi-scan">
      <SeverityCounts summary={r.summary} compact />
      <p className="subtle">{t("dockerfileInsights.scan.scanned", "Scanned {{date}} with {{scanners}}", { date: formatDate(r.scannedMs / 1000), scanners: scannedWith(scanRuns(r)) })}</p>
      <span className="dfi-actions">
        <Link className="link dfi-link" href={`/images/${encodeURIComponent(image)}?tab=security`}>
          {t("dockerfileInsights.scan.open", "Open Report")}
        </Link>
        <Button size="sm" icon={RefreshCw} isPending={busy} onPress={() => pulling.mutate()}>
          {t("dockerfileInsights.scan.again", "Scan Again")}
        </Button>
      </span>
    </div>
  );
}

// ───────────── Validate ─────────────

interface ValidateRun {
  status: "running" | "done" | "failed" | "cancelled";
  jobId: string | null;
  /** The text it checked, to tell when the editor's has moved on. */
  text: string;
  result: Validation | null;
  error: EngineErrorPayload | null;
}

// The last check of each Dockerfile, kept while Quayside runs, so switching tabs doesn't lose it and a
// check that's still running finishes into the panel when it comes back.
const runs = new Map<string, ValidateRun>();
const listeners = new Set<() => void>();
const subscribe = (listener: () => void) => (listeners.add(listener), () => void listeners.delete(listener));
function record(path: string, run: ValidateRun) {
  runs.set(path, run);
  for (const listener of listeners) listener();
}

const name = (path: string) => path.split(/[\\/]/).filter(Boolean).slice(-2).join("/") || path;

export function ValidatePanel({ check, text, engine, onJump }: InsightProps) {
  const t = useT();
  const { activeInfo, engines } = useEngine();
  const { transferTask, cancel } = useActivity();
  const run = useSyncExternalStore(subscribe, () => runs.get(check.path));
  const info = engine == null ? undefined : activeInfo?.kind === engine ? activeInfo : engines.find((e) => e.kind === engine);
  const support = supportOf(info, "builds.check");

  if (!engine)
    return (
      <div className="dfi">
        <div className="dfi-main">
          <p className="subtle">{t("dockerfileInsights.validate.noEngine", "Choose an engine to run BuildKit's checks.")}</p>
        </div>
      </div>
    );
  if (support?.support === "unsupported") {
    return (
      <div className="dfi">
        <div className="dfi-main">
          <Banner tone="info" icon={Ban} title={t("dockerfileInsights.validate.unsupported", "{{engine}} can't run BuildKit's checks", { engine: engineNames[engine] })}>
            {support.reason}
          </Banner>
        </div>
      </div>
    );
  }

  const start = () => {
    const snapshot = text;
    const path = check.path;
    record(path, { status: "running", jobId: null, text: snapshot, result: runs.get(path)?.result ?? null, error: null });
    void transferTask(
      engine,
      t("dockerfileInsights.validate.job", "Check {{name}} with BuildKit", { name: name(path) }),
      (jobId) => {
        record(path, { ...(runs.get(path) as ValidateRun), jobId });
        return insightsApi.validate(engine, snapshot, path, check.context, jobId).catch((error: EngineErrorPayload) => {
          record(path, { status: error.code === "cancelled" ? "cancelled" : "failed", jobId: null, text: snapshot, result: null, error: error.code === "cancelled" ? null : error });
          throw error;
        });
      },
      () => null,
      "task",
    ).then((result) => {
      if (result) record(path, { status: "done", jobId: null, text: snapshot, result, error: null });
    });
  };

  const running = run?.status === "running";
  const result = run?.result ?? null;
  const stale = !!run && !running && run.text !== text;
  return (
    <div className="dfi">
      <div className="dfi-main">
        <div className="dfi-bar">
          <span className="dfi-summary">
            <T
              id="dockerfileInsights.validate.intro"
              message="Runs BuildKit's own checks on the text in the editor without building anything, as {{command}} does."
              values={{
                // i18n-ignore: a command
                command: <code className="mono dfi-command">docker build --check</code>,
              }}
            />
          </span>
          <span className="dfi-actions">
            {running && run?.jobId && (
              <Button size="sm" icon={Square} onPress={() => cancel(run.jobId as string)}>
                {t("dockerfileInsights.validate.cancel", "Cancel")}
              </Button>
            )}
            <Button size="sm" icon={ListChecks} isPending={running} onPress={start}>
              {result || run?.error ? t("dockerfileInsights.validate.again", "Validate Again") : t("dockerfileInsights.validate.run", "Validate")}
            </Button>
          </span>
        </div>
        <p className="dfi-status" role="status">
          {running
            ? t("dockerfileInsights.validate.running", "BuildKit is checking the text. It looks up each base image in its registry.")
            : run?.status === "cancelled"
              ? t("dockerfileInsights.validate.cancelled", "The check was cancelled.")
              : stale
                ? t("dockerfileInsights.validate.stale", "The text changed since this check.")
                : ""}
        </p>
        {run?.error && (
          <Banner tone={run.error.code === "unsupported" ? "info" : "danger"} icon={run.error.code === "unsupported" ? Info : CircleX} title={t("dockerfileInsights.validate.failed", "BuildKit couldn't check the Dockerfile")} quiet>
            {run.error.message}
          </Banner>
        )}
        {result && <ValidationResult result={result} findings={check.findings} onJump={onJump} />}
      </div>
    </div>
  );
}

function ValidationResult({ result, findings, onJump }: { result: Validation; findings: DockerfileFinding[]; onJump: (line: number) => void }) {
  const t = useT();
  const agreed = result.warnings.filter((w) => agreeing(w, findings)).length;
  const time = formatStepTime(result.tookMs);
  let summary: ReactNode;
  if (result.error) {
    summary = (
      <Banner
        tone="danger"
        icon={CircleX}
        title={t("dockerfileInsights.validate.stop", "BuildKit can't read this Dockerfile")}
        actions={result.error.line != null && <JumpButton line={result.error.line} label={result.error.message} onJump={onJump} />}
        quiet
      >
        {result.error.message}
      </Banner>
    );
  } else if (result.warnings.length === 0) {
    summary = (
      <Banner tone="ok" icon={CircleCheck} title={t("dockerfileInsights.validate.clean", "BuildKit found nothing to warn about")} quiet>
        {t("dockerfileInsights.validate.cleanBody", "Checked in {{time}}.", { time })}
      </Banner>
    );
  } else {
    summary = (
      <p className="dfi-summary">
        {t("dockerfileInsights.validate.found", { one: "BuildKit found {{count}} warning in {{time}}.", other: "BuildKit found {{count}} warnings in {{time}}." }, { count: result.warnings.length, time })}{" "}
        {agreed === result.warnings.length
          ? t("dockerfileInsights.validate.allAgree", "Quayside's checks found each one too.")
          : agreed > 0
            ? t("dockerfileInsights.validate.someAgree", { one: "Quayside's checks found {{count}} of them too.", other: "Quayside's checks found {{count}} of them too." }, { count: agreed })
            : t("dockerfileInsights.validate.noneAgree", "Quayside's checks look for other things.")}
      </p>
    );
  }
  return (
    <>
      {summary}
      {result.warnings.length > 0 && (
        <ul className="dfi-rows" aria-label={t("dockerfileInsights.validate.list", "BuildKit's warnings")}>
          {result.warnings.map((w, i) => (
            <BuildKitWarning key={`${w.rule}-${w.line ?? "file"}-${i}`} warning={w} agrees={agreeing(w, findings)} onJump={onJump} />
          ))}
        </ul>
      )}
    </>
  );
}

function BuildKitWarning({ warning, agrees, onJump }: { warning: BuildCheck; agrees: DockerfileFinding | null; onJump: (line: number) => void }) {
  const t = useT();
  return (
    <InsightRow
      severity="warning"
      title={warning.rule}
      mono
      tag={
        agrees && (
          <span className="tag dfi-agree" title={t("dockerfileInsights.validate.agreesTitle", "Quayside's {{rule}} check found this too.", { rule: agrees.rule })}>
            <ShieldCheck size={12} aria-hidden="true" /> {t("dockerfileInsights.validate.agrees", "Quayside agrees")}
          </span>
        )
      }
      jump={
        warning.line != null ? (
          <JumpButton line={warning.line} label={warning.rule} onJump={onJump} />
        ) : (
          <span className="subtle dfi-whole">
            <Timer size={12} aria-hidden="true" /> {t("dockerfileInsights.validate.wholeBuild", "The whole build")}
          </span>
        )
      }
    >
      <p>{warning.detail}</p>
      {warning.description && warning.description !== warning.detail && <p className="subtle">{warning.description}</p>}
      {warning.url && (
        <span>
          <Button size="sm" variant="quiet" icon={ExternalLink} aria-label={t("dockerfileInsights.validate.docsFor", "Docker's page on {{rule}}", { rule: warning.rule })} onPress={() => void openUrl(warning.url as string)}>
            {t("dockerfileInsights.validate.docs", "Docker's Page")}
          </Button>
        </span>
      )}
    </InsightRow>
  );
}
