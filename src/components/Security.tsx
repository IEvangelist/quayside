import { NoResults } from "./NoResults";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Download, ExternalLink, RefreshCw, ShieldCheck, Sparkles, Trash, TriangleExclamationPoint } from "lucide-react";
import { openAssist, useAiOn } from "../lib/ai";
import { useMemo, useState } from "react";
import { Button as AriaButton, Cell, Link, Row, Table, TableBody, TableHeader } from "react-aria-components";
import { api, type Rating, type ScannerKind, type ScanReport, type ScanRun, type Severity, type SeveritySummary } from "../lib/api";
import { usePreferences, type PreferredScanner } from "../lib/preferences";
import { useActivity, useJobs, type Job } from "../lib/activity";
import { useActiveKind } from "../lib/engine";
import { T, t, useT, type Translate } from "../lib/i18n";
import { formatList } from "../lib/lists";
import { formatLocale } from "../lib/locale";
import { SortableColumn, TableFrame } from "../lib/list";
import { useUi } from "../lib/ui";
import { CopyButton } from "./DetailLayout";
import { LockTag } from "./LockTag";
import { Banner, Button, EmptyState, IconButton, SearchFilter, Segmented, SkeletonRows } from "./ui";
import { useColumnLayout, type ColumnSpec } from "../lib/columns";

const vulnColumns = (t: Translate): (ColumnSpec & { id: string; label: string; className: string })[] => [
  { id: "id", label: t("imageSecurity.column.id", "Vulnerability"), className: "", min: 120, max: 220 },
  { id: "severity", label: t("imageSecurity.column.severity", "Severity"), className: "col-sev", min: 88, max: 140, keep: true },
  { id: "package", label: t("imageSecurity.column.package", "Package"), className: "", min: 120, max: 300, hide: 2 },
  { id: "fixed", label: t("imageSecurity.column.fixed", "Fixed In"), className: "col-size", min: 72, max: 200, hide: 3 },
  { id: "title", label: t("imageSecurity.column.title", "Summary"), className: "", min: 160, max: 640, grow: 1, hide: 4 },
];

/** With AI on, each finding can be explained for this image. */
const explainColumn = (t: Translate) => ({ id: "explain", label: t("imageSecurity.column.explain", "Explain"), className: "col-actions", fixed: true });

/** When more than one scanner ran, which found each finding and how each rated it. */
const foundColumn = (t: Translate) => ({ id: "found", label: t("imageSecurity.column.found", "Found By"), className: "", min: 96, max: 220, hide: 3 });

/** The scanners a report used; reports from before scans joined scanners name only one. */
export function scanRuns(report: ScanReport): ScanRun[] {
  return report.scanners?.length ? report.scanners : [{ kind: report.scanner, version: report.scannerVersion, found: report.vulnerabilities.length }];
}

/** "Trivy 0.77.0 and Grype 0.124.0": the scanners that finished. */
export const scannedWith = (runs: ScanRun[]) => formatList(runs.filter((r) => !r.error).map((r) => `${SCANNERS[r.kind].name}${r.version ? ` ${r.version}` : ""}`));

/** "Trivy · Grype", or "Trivy Medium · Grype High" when they rated it differently. */
export function foundBy(ratings: Rating[]) {
  const differ = new Set(ratings.map((r) => r.severity)).size > 1;
  return ratings.map((r) => (differ ? t("imageSecurity.foundBy.rating", "{{scanner}} {{severity}}", { scanner: SCANNERS[r.scanner].name, severity: severityLabel(r.severity, t) }) : SCANNERS[r.scanner].name)).join(" · ");
}

function severityLabel(severity: Severity, t: Translate) {
  switch (severity) {
    case "critical":
      return t("imageSecurity.severity.critical", "Critical");
    case "high":
      return t("imageSecurity.severity.high", "High");
    case "medium":
      return t("imageSecurity.severity.medium", "Medium");
    case "low":
      return t("imageSecurity.severity.low", "Low");
    default:
      return t("imageSecurity.severity.unknown", "Unknown");
  }
}

function severityCount(severity: Exclude<Severity, "unknown">, count: number, t: Translate) {
  switch (severity) {
    case "critical":
      return t("imageSecurity.count.critical", { one: "{{count}} critical", other: "{{count}} critical" }, { count });
    case "high":
      return t("imageSecurity.count.high", { one: "{{count}} high", other: "{{count}} high" }, { count });
    case "medium":
      return t("imageSecurity.count.medium", { one: "{{count}} medium", other: "{{count}} medium" }, { count });
    case "low":
      return t("imageSecurity.count.low", { one: "{{count}} low", other: "{{count}} low" }, { count });
  }
}

export const SEVERITIES: { id: Exclude<Severity, "unknown">; label: string; short: string }[] = [
  { id: "critical", get label() { return severityLabel("critical", t); }, get short() { return t("imageSecurity.severity.criticalShort", "C"); } },
  { id: "high", get label() { return severityLabel("high", t); }, get short() { return t("imageSecurity.severity.highShort", "H"); } },
  { id: "medium", get label() { return severityLabel("medium", t); }, get short() { return t("imageSecurity.severity.mediumShort", "M"); } },
  { id: "low", get label() { return severityLabel("low", t); }, get short() { return t("imageSecurity.severity.lowShort", "L"); } },
];

/** Severity counts as four small pills; zeros fade so the eye lands on what matters. */
export function SeverityCounts({ summary, compact = false }: { summary: SeveritySummary; compact?: boolean }) {
  const t = useT();
  const total = summary.critical + summary.high + summary.medium + summary.low + summary.unknown;
  if (total === 0) {
    return (
      <span className="sev-clean">
        <ShieldCheck size={14} aria-hidden="true" /> {t("imageSecurity.counts.none", "No known vulnerabilities")}
      </span>
    );
  }
  return (
    <span className="sev-counts" role="img" aria-label={SEVERITIES.map((s) => severityCount(s.id, summary[s.id], t)).join(", ")}>
      {SEVERITIES.map((s) => (
        <span key={s.id} className="sev-pill" data-sev={s.id} data-zero={summary[s.id] === 0 || undefined} title={severityCount(s.id, summary[s.id], t)} aria-hidden="true">
          <b>{summary[s.id]}</b>
          {compact ? s.short : ` ${s.label}`}
        </span>
      ))}
    </span>
  );
}

export function useScanners() {
  return useQuery({ queryKey: ["security", "scanners"], queryFn: api.securityScanners, staleTime: 60_000 });
}

/** What each scanner is, in a line, and where to get it. */
export const SCANNERS: Record<ScannerKind, { name: string; maker: string; size: string; strength: string; winget: string; docs: string }> = {
  trivy: {
    // i18n-ignore-start: product and company names
    name: "Trivy",
    maker: "Aqua Security",
    // i18n-ignore-end
    get size() { return t("imageSecurity.scanner.trivySize", "about 50 MB"); },
    get strength() { return t("imageSecurity.scanner.trivyStrength", "Fast, with the broadest coverage. Rates severity the way each distro does, so it's the closest to what will actually get patched."); },
    winget: "AquaSecurity.Trivy",
    docs: "https://trivy.dev/latest/getting-started/installation/",
  },
  grype: {
    // i18n-ignore-start: product and company names
    name: "Grype",
    maker: "Anchore",
    // i18n-ignore-end
    get size() { return t("imageSecurity.scanner.grypeSize", "about 30 MB"); },
    get strength() { return t("imageSecurity.scanner.grypeStrength", "Rates severity by CVSS, so it often flags more as high. A good second opinion, and it pairs with Syft SBOMs."); },
    winget: "Anchore.Grype",
    docs: "https://github.com/anchore/grype#installation",
  },
};

const scanJobs = new Map<string, string>();
const installJobs = new Map<ScannerKind, string>();
/** The ids of the jobs running now, which a scan or a download is found among by the id it kept. */
const runningIds = (jobs: Job[]) => jobs.flatMap((job) => (job.status === "running" ? [job.id] : []));

/** Scans run as Activity jobs, so they stream progress, can be cancelled and survive navigation. */
export function useSecurityActions() {
  const t = useT();
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const { runTask } = useActivity();
  const running = useJobs(runningIds);
  const { confirm } = useUi();
  const { preferences } = usePreferences();
  const scan = (image: string, imageId: string | null = null, scanner: PreferredScanner = preferences.scanWith) =>
    runTask(engine, t("imageSecurity.job.scan", "Scan {{image}}", { image }), (id, onOutput) => (scanJobs.set(image, id), api.securityScan(engine, image, imageId, id, onOutput, scanner === "all" ? null : scanner).then(() => undefined)), {
      title: t("imageSecurity.job.scanned", "Scanned {{image}}", { image }),
      action: { label: t("imageSecurity.job.viewReport", "View Report"), href: `/images/${encodeURIComponent(image)}?tab=security` },
      invalidate: ["security"],
    });
  const scanning = (image: string) => running.includes(scanJobs.get(image) ?? "");
  const install = async (kind: ScannerKind) => {
    const s = SCANNERS[kind];
    const ok = await confirm({
      title: t("imageSecurity.install.title", "Get {{name}}?", { name: s.name }),
      body: t("imageSecurity.install.body", "Quayside downloads {{name}}, {{maker}}'s open source scanner ({{size}}), from its official GitHub release into Quayside's own folder, and checks it against the published checksum. Nothing is installed system-wide, and you can remove it here at any time.", { name: s.name, maker: s.maker, size: s.size }),
      confirmLabel: t("imageSecurity.install.confirm", "Download {{name}}", { name: s.name }),
    });
    if (!ok) return;
    runTask(engine, t("imageSecurity.job.get", "Get {{name}}", { name: s.name }), (id, onOutput) => (installJobs.set(kind, id), api.securityInstall(id, onOutput, kind)), {
      title: t("imageSecurity.job.ready", "{{name}} is ready", { name: s.name }),
      invalidate: [],
      // The scanner list isn't engine-scoped, so it's refreshed by its own key once the job is done.
      after: () => void queryClient.invalidateQueries({ queryKey: ["security", "scanners"] }),
    });
  };
  return { scan, scanning, install };
}

/** The scanners Quayside can use: what each is, whether it's here, and which one scans. */
export function ScannerCard() {
  const t = useT();
  const scanners = useScanners();
  const { install } = useSecurityActions();
  const running = useJobs(runningIds);
  const { preferences, update, managed } = usePreferences();
  const queryClient = useQueryClient();
  // i18n-ignore: a user-agent token
  const isWindows = navigator.userAgent.includes("Windows");

  if (scanners.isPending) return <SkeletonRows rows={2} label={t("imageSecurity.scanners.checking", "Checking for scanners")} />;
  const found = scanners.data ?? [];
  const has = (kind: ScannerKind) => found.find((x) => x.kind === kind);
  // A single scanner when one is chosen and installed; otherwise every installed one scans.
  const choice: PreferredScanner = preferences.scanWith !== "all" && has(preferences.scanWith) ? preferences.scanWith : "all";
  const scans = (kind: ScannerKind) => !!has(kind) && (choice === "all" || choice === kind);
  return (
    <section className="scanners" aria-labelledby="scanners-title">
      <div className="scanners-head">
        <h2 id="scanners-title" className="scanners-title">
          {t("imageSecurity.scanners.title", "Scanners")}
        </h2>
        <span className="subtle">
          {found.length === 0
            ? t("imageSecurity.scanners.none", "Scanning needs one of these. Both are free and open source.")
            : found.length > 1 && choice === "all"
              ? t("imageSecurity.scanners.joined", "Both scan, and their findings are joined. Free, open source and run on this machine.")
              : t("imageSecurity.scanners.local", "Free, open source and run on this machine. Images never leave it.")}
        </span>
        <span className="toolbar-spacer" />
        {found.length > 1 && <span className="subtle" aria-hidden="true">{t("imageSecurity.scanners.scanWith", "Scan with")}</span>}
        {found.length > 1 && "scanWith" in managed.locked && <LockTag source={managed.sources.scanWith ?? t("imageSecurity.scanners.policy", "your organization's policy")} />}
        {found.length > 1 && (
          <Segmented<PreferredScanner>
            label={t("imageSecurity.scanners.scanWith", "Scan with")}
            value={choice}
            isDisabled={"scanWith" in managed.locked}
            onChange={(scanWith) => update({ scanWith })}
            options={[{ id: "all", label: t("imageSecurity.scanners.all", "All") }, ...found.map((x) => ({ id: x.kind, label: SCANNERS[x.kind].name }))]}
          />
        )}
      </div>
      <ul className="scanner-list">
        {(Object.keys(SCANNERS) as ScannerKind[]).map((kind) => {
          const s = SCANNERS[kind];
          const here = has(kind);
          const getting = running.includes(installJobs.get(kind) ?? "");
          return (
            <li key={kind} className="scanner-row" data-active={scans(kind) || undefined}>
              <ShieldCheck size={18} className="scanner-icon" aria-hidden="true" />
              <div className="scanner-copy">
                <span className="scanner-name">
                  <strong>{s.name}</strong>
                  <span className="subtle">{s.maker}</span>
                  {here && <span className="scanner-tag">{scans(kind) ? t("imageSecurity.scanners.scans", "Scans") : t("imageSecurity.scanners.installed", "Installed")}</span>}
                </span>
                <span className="muted">{s.strength}</span>
                {here ? (
                  <span className="subtle num">
                    {here.version ? `${t("imageSecurity.scanners.version", "Version {{version}}", { version: here.version })} · ` : ""}
                    {here.managed ? t("imageSecurity.scanners.managed", "Downloaded by Quayside") : t("imageSecurity.scanners.system", "Installed on this machine")}
                  </span>
                ) : (
                  isWindows && (
                    <span className="scanner-alt">
                      <span className="subtle">{t("imageSecurity.scanners.orInstall", "Or install it yourself:")}</span>
                      {/* i18n-ignore: a command */}
                      <code className="mono">winget install {s.winget}</code>
                      <CopyButton value={`winget install ${s.winget}`} label={t("imageSecurity.scanners.copyWinget", "Copy the WinGet command for {{name}}", { name: s.name })} />
                    </span>
                  )
                )}
              </div>
              <span className="toolbar-spacer" />
              {here ? (
                here.managed && (
                  <IconButton
                    size="sm"
                    icon={Trash}
                    label={t("imageSecurity.scanners.remove", "Remove Quayside's copy of {{name}}", { name: s.name })}
                    tooltip={t("imageSecurity.scanners.remove", "Remove Quayside's copy of {{name}}", { name: s.name })}
                    onPress={() => {
                      // The row updates at once; the list is checked again once the file is gone.
                      queryClient.setQueryData<{ kind: ScannerKind }[]>(["security", "scanners"], (list) => list?.filter((x) => x.kind !== kind));
                      void api.securityUninstall(kind).finally(() => queryClient.invalidateQueries({ queryKey: ["security", "scanners"] }));
                    }}
                  />
                )
              ) : isWindows ? (
                <Button variant={found.length === 0 && kind === "trivy" ? "primary" : "default"} icon={Download} isPending={getting} isDisabled={getting} onPress={() => void install(kind)}>
                  {t("imageSecurity.scanners.get", "Get {{name}}", { name: s.name })}
                </Button>
              ) : (
                <Button icon={ExternalLink} onPress={() => void openUrl(s.docs)}>
                  {t("imageSecurity.scanners.howToInstall", "How to Install")}
                </Button>
              )}
            </li>
          );
        })}
      </ul>
    </section>
  );
}

/** A single image's report: severity summary, then every finding with a filter. */
export function ImageSecurity({ reference, imageId }: { reference: string; imageId: string | null }) {
  const t = useT();
  const engine = useActiveKind();
  const scanners = useScanners();
  const { scan, scanning } = useSecurityActions();
  const report = useQuery({ queryKey: [engine, "security", reference], queryFn: () => api.securityReport(engine, reference), staleTime: 0 });
  const [query, setQuery] = useState("");
  const [only, setOnly] = useState<Severity | null>(null);
  const busy = scanning(reference);
  const r = report.data;
  const rows = useMemo(() => {
    const q = query.trim().toLowerCase();
    return (r?.vulnerabilities ?? []).filter((v) => (!only || v.severity === only) && (!q || `${v.id} ${v.package} ${v.title ?? ""}`.toLowerCase().includes(q)));
  }, [r, query, only]);

  const aiOn = useAiOn();
  const runs = r ? scanRuns(r) : [];
  const joined = runs.filter((x) => !x.error).length > 1;
  const specs = useMemo(() => {
    const vuln = vulnColumns(t);
    return [...vuln.slice(0, 2), ...(joined ? [foundColumn(t)] : []), ...vuln.slice(2), ...(aiOn ? [explainColumn(t)] : [])];
  }, [t, joined, aiOn]);
  const layout = useColumnLayout("vulnerabilities", specs, rows);
  const columns = layout.columns;
  // The same objects from render to render, so React Aria keeps the rows it has (docs/performance.md).
  const items = useMemo(() => rows.map((v, i) => ({ ...v, key: `${v.id}-${v.package}-${i}` })), [rows]);
  if (report.isPending) return <SkeletonRows rows={4} label={t("imageSecurity.report.loading", "Loading the security report")} />;
  if (!r) {
    return (
      <div className="security-panel">
        {!scanners.data?.length && <ScannerCard />}
        <EmptyState
          art={<ShieldCheck size={36} className="subtle" />}
          title={t("imageSecurity.report.notScanned", "Not scanned yet")}
          actions={
            <Button variant="primary" icon={ShieldCheck} isDisabled={!scanners.data?.length || busy} isPending={busy} onPress={() => scan(reference, imageId)}>
              {t("imageSecurity.report.scan", "Scan Image")}
            </Button>
          }
        >
          {t("imageSecurity.report.notScannedBody", "A scan lists known vulnerabilities in this image's operating system packages and libraries, by severity, with the version that fixes each one.")}
        </EmptyState>
      </div>
    );
  }
  const stale = imageId && r.imageId && r.imageId !== imageId;
  return (
    <div className="security-panel">
      <div className="security-head">
        <SeverityCounts summary={r.summary} />
        {r.summary.fixable > 0 && <span className="subtle">{t("imageSecurity.report.fixable", { one: "{{count}} fix available", other: "{{count}} fixes available" }, { count: r.summary.fixable })}</span>}
        <span className="toolbar-spacer" />
        <span className="subtle num" title={new Date(r.scannedMs).toLocaleString(formatLocale())}>
          {t("imageSecurity.report.scanned", "Scanned {{date}} with {{scanners}}", { date: new Date(r.scannedMs).toLocaleDateString(formatLocale()), scanners: scannedWith(runs) })}
        </span>
        <Button size="sm" icon={RefreshCw} isPending={busy} isDisabled={busy || !scanners.data?.length} onPress={() => scan(reference, imageId)}>
          {t("imageSecurity.report.scanAgain", "Scan Again")}
        </Button>
      </div>
      {runs
        .filter((x) => x.error)
        .map((x) => (
          <Banner key={x.kind} tone="warn" icon={TriangleExclamationPoint} title={t("imageSecurity.report.scannerFailed", "{{name}} couldn't finish this scan", { name: SCANNERS[x.kind].name })}>
            {t("imageSecurity.report.partial", "{{error}} The report shows what {{scanners}} found.", { error: x.error ?? "", scanners: scannedWith(runs) })}
          </Banner>
        ))}
      {stale && (
        <Banner tone="warn" icon={TriangleExclamationPoint} title={t("imageSecurity.report.stale", "This report is for an older version of the image")}>
          {t("imageSecurity.report.staleBody", "The image changed since it was scanned. Scan it again for current results.")}
        </Banner>
      )}
      {r.vulnerabilities.length > 0 && (
        <>
          <div className="toolbar" role="search">
            <SearchFilter label={t("imageSecurity.filter.label", "Filter vulnerabilities")} value={query} onChange={setQuery} placeholder={t("imageSecurity.filter.placeholder", "Filter by ID, package or summary…")} />
            <span className="suggest-row" role="group" aria-label={t("imageSecurity.filter.severity", "Show one severity")}>
              {SEVERITIES.filter((s) => r.summary[s.id] > 0).map((s) => (
                <AriaButton key={s.id} className="suggest-chip sev-chip" data-sev={s.id} aria-pressed={only === s.id} onPress={() => setOnly(only === s.id ? null : s.id)}>
                  {s.label} · {r.summary[s.id]}
                </AriaButton>
              ))}
            </span>
          </div>
          {rows.length === 0 ? (
            <NoResults
              what="vulnerabilities"
              fact={query.trim() ? <T id="imageSecurity.noResults.query" message="No vulnerabilities match “{{query}}”." values={{ query: <span className="no-results-query">{query.trim()}</span> }} /> : t("imageSecurity.noResults.filters", "No vulnerabilities match these filters.")}
              query={query}
              onClear={() => {
                setQuery("");
                setOnly(null);
              }}
              clearLabel={t("imageSecurity.filter.clear", "Clear Filters")}
            />
          ) : (
          <TableFrame ref={layout.ref} {...layout.containerProps} rows={items.length}>
            <Table aria-label={t("imageSecurity.table.label", "Vulnerabilities in {{image}}", { image: reference })} className="table">
              <TableHeader columns={columns} dependencies={[layout.columnProps]}>
                {(col) => (
                  <SortableColumn id={col.id} {...layout.columnProps(col.id)} className={col.className} allowsSorting={false} isRowHeader={col.id === "id"}>
                    {col.label}
                  </SortableColumn>
                )}
              </TableHeader>
              <TableBody items={items} dependencies={[columns, engine, reference, t]}>
                {(v) => (
                  <Row id={v.key} columns={columns} className="react-aria-Row" dependencies={[engine, reference, t]}>
                    {(col) => {
                      switch (col.id) {
                        case "id":
                          return (
                            <Cell textValue={v.id}>
                              {v.url && /^https?:\/\//.test(v.url) ? (
                                <Link className="cell-link mono" onPress={() => void openUrl(v.url!)}>
                                  {v.id}
                                </Link>
                              ) : (
                                <span className="mono">{v.id}</span>
                              )}
                            </Cell>
                          );
                        case "severity":
                          return (
                            <Cell textValue={v.severity}>
                              <span className="sev-pill" data-sev={v.severity}>
                                {severityLabel(v.severity, t)}
                              </span>
                            </Cell>
                          );
                        case "package":
                          return (
                            <Cell textValue={v.package}>
                              <span className="mono truncate" title={`${v.package} ${v.installed}`}>
                                {v.package} <span className="subtle">{v.installed}</span>
                              </span>
                            </Cell>
                          );
                        case "found": {
                          const text = foundBy(v.ratings ?? []);
                          return (
                            <Cell textValue={text}>
                              <span className="muted truncate" title={text}>
                                {text || "—"}
                              </span>
                            </Cell>
                          );
                        }
                        case "fixed":
                          return (
                            <Cell textValue={v.fixed ?? t("imageSecurity.fixed.none", "No fix yet")}>
                              {v.fixed ? <span className="mono">{v.fixed}</span> : <span className="subtle">{t("imageSecurity.fixed.none", "No fix yet")}</span>}
                            </Cell>
                          );
                        case "explain":
                          return (
                            <Cell textValue={t("imageSecurity.explain.text", "Explain {{id}}", { id: v.id })}>
                              <IconButton
                                size="sm"
                                icon={Sparkles}
                                label={t("imageSecurity.explain.label", "Explain {{id}} in {{package}}", { id: v.id, package: v.package })}
                                tooltip={t("imageSecurity.explain.action", "Explain")}
                                onPress={() =>
                                  openAssist({
                                    label: t("imageSecurity.explain.action", "Explain"),
                                    subject: t("imageSecurity.explain.subject", "{{id}} in {{package}}", { id: v.id, package: v.package }),
                                    input: () => ({
                                      assist: "vulnerability",
                                      engine,
                                      image: reference,
                                      vulnerability: { id: v.id, severity: v.severity, package: v.package, installed: v.installed, fixed: v.fixed, title: v.title, url: v.url },
                                    }),
                                  })
                                }
                              />
                            </Cell>
                          );
                        default:
                          return (
                            <Cell textValue={v.title ?? ""}>
                              <span className="muted truncate" title={v.title ?? undefined}>
                                {v.title ?? "—"}
                              </span>
                            </Cell>
                          );
                      }
                    }}
                  </Row>
                )}
              </TableBody>
            </Table>
          </TableFrame>
          )}
        </>
      )}
    </div>
  );
}

