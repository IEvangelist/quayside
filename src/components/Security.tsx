import { NoResults } from "./NoResults";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Download, ExternalLink, RefreshCw, ShieldCheck, Sparkles, Trash, TriangleExclamationPoint } from "lucide-react";
import { openAssist, useAiOn } from "../lib/ai";
import { useMemo, useState } from "react";
import { Button as AriaButton, Cell, Link, Row, Table, TableBody, TableHeader } from "react-aria-components";
import { api, type Rating, type ScannerKind, type ScanReport, type ScanRun, type Severity, type SeveritySummary } from "../lib/api";
import { usePreferences, type PreferredScanner } from "../lib/preferences";
import { useActivity } from "../lib/activity";
import { useActiveKind } from "../lib/engine";
import { pluralize } from "../lib/format";
import { SortableColumn, TableFrame } from "../lib/list";
import { useUi } from "../lib/ui";
import { CopyButton } from "./DetailLayout";
import { LockTag } from "./LockTag";
import { Banner, Button, EmptyState, IconButton, SearchFilter, Segmented, SkeletonRows } from "./ui";
import { useColumnLayout, type ColumnSpec } from "../lib/columns";

const VULN_COLUMNS: (ColumnSpec & { id: string; label: string; className: string })[] = [
  { id: "id", label: "Vulnerability", className: "", min: 120, max: 220 },
  { id: "severity", label: "Severity", className: "col-sev", min: 88, max: 140, keep: true },
  { id: "package", label: "Package", className: "", min: 120, max: 300, hide: 2 },
  { id: "fixed", label: "Fixed In", className: "col-size", min: 72, max: 200, hide: 3 },
  { id: "title", label: "Summary", className: "", min: 160, max: 640, grow: 1, hide: 4 },
];

/** With AI on, each finding can be explained for this image. */
const EXPLAIN_COLUMN = { id: "explain", label: "Explain", className: "col-actions", fixed: true };

/** When more than one scanner ran, which found each finding and how each rated it. */
const FOUND_COLUMN = { id: "found", label: "Found By", className: "", min: 96, max: 220, hide: 3 };

/** The scanners a report used; reports from before scans joined scanners name only one. */
export function scanRuns(report: ScanReport): ScanRun[] {
  return report.scanners?.length ? report.scanners : [{ kind: report.scanner, version: report.scannerVersion, found: report.vulnerabilities.length }];
}

/** "Trivy 0.77.0 and Grype 0.124.0": the scanners that finished. */
export function scannedWith(runs: ScanRun[]) {
  const names = runs.filter((r) => !r.error).map((r) => `${SCANNERS[r.kind].name}${r.version ? ` ${r.version}` : ""}`);
  return names.length > 1 ? `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}` : (names[0] ?? "");
}

/** "Trivy · Grype", or "Trivy Medium · Grype High" when they rated it differently. */
export function foundBy(ratings: Rating[]) {
  const differ = new Set(ratings.map((r) => r.severity)).size > 1;
  return ratings.map((r) => (differ ? `${SCANNERS[r.scanner].name} ${r.severity[0].toUpperCase()}${r.severity.slice(1)}` : SCANNERS[r.scanner].name)).join(" · ");
}

export const SEVERITIES: { id: Exclude<Severity, "unknown">; label: string; short: string }[] = [
  { id: "critical", label: "Critical", short: "C" },
  { id: "high", label: "High", short: "H" },
  { id: "medium", label: "Medium", short: "M" },
  { id: "low", label: "Low", short: "L" },
];

/** Severity counts as four small pills; zeros fade so the eye lands on what matters. */
export function SeverityCounts({ summary, compact = false }: { summary: SeveritySummary; compact?: boolean }) {
  const total = summary.critical + summary.high + summary.medium + summary.low + summary.unknown;
  if (total === 0) {
    return (
      <span className="sev-clean">
        <ShieldCheck size={14} aria-hidden="true" /> No known vulnerabilities
      </span>
    );
  }
  return (
    <span className="sev-counts" role="img" aria-label={SEVERITIES.map((s) => `${summary[s.id]} ${s.label.toLowerCase()}`).join(", ")}>
      {SEVERITIES.map((s) => (
        <span key={s.id} className="sev-pill" data-sev={s.id} data-zero={summary[s.id] === 0 || undefined} title={`${summary[s.id]} ${s.label.toLowerCase()}`} aria-hidden="true">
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
    name: "Trivy",
    maker: "Aqua Security",
    size: "about 50 MB",
    strength: "Fast, with the broadest coverage. Rates severity the way each distro does, so it's the closest to what will actually get patched.",
    winget: "AquaSecurity.Trivy",
    docs: "https://trivy.dev/latest/getting-started/installation/",
  },
  grype: {
    name: "Grype",
    maker: "Anchore",
    size: "about 30 MB",
    strength: "Rates severity by CVSS, so it often flags more as high. A good second opinion, and it pairs with Syft SBOMs.",
    winget: "Anchore.Grype",
    docs: "https://github.com/anchore/grype#installation",
  },
};

/** Scans run as Activity jobs, so they stream progress, can be cancelled and survive navigation. */
export function useSecurityActions() {
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const { runTask, jobs } = useActivity();
  const { confirm } = useUi();
  const { preferences } = usePreferences();
  const scan = (image: string, imageId: string | null = null, scanner: PreferredScanner = preferences.scanWith) =>
    runTask(engine, `Scan ${image}`, (id, onOutput) => api.securityScan(engine, image, imageId, id, onOutput, scanner === "all" ? null : scanner).then(() => undefined), {
      title: `Scanned ${image}`,
      action: { label: "View Report", href: `/images/${encodeURIComponent(image)}?tab=security` },
      invalidate: ["security"],
    });
  const scanning = (image: string) => jobs.some((j) => j.kind === "task" && j.status === "running" && j.title === `Scan ${image}`);
  const install = async (kind: ScannerKind) => {
    const s = SCANNERS[kind];
    const ok = await confirm({
      title: `Get ${s.name}?`,
      body: `Quayside downloads ${s.name}, ${s.maker}'s open source scanner (${s.size}), from its official GitHub release into Quayside's own folder, and checks it against the published checksum. Nothing is installed system-wide, and you can remove it here at any time.`,
      confirmLabel: `Download ${s.name}`,
    });
    if (!ok) return;
    runTask(engine, `Get ${s.name}`, (id, onOutput) => api.securityInstall(id, onOutput, kind), {
      title: `${s.name} is ready`,
      invalidate: [],
      // The scanner list isn't engine-scoped, so it's refreshed by its own key once the job is done.
      after: () => void queryClient.invalidateQueries({ queryKey: ["security", "scanners"] }),
    });
  };
  return { scan, scanning, install };
}

/** The scanners Quayside can use: what each is, whether it's here, and which one scans. */
export function ScannerCard() {
  const scanners = useScanners();
  const { install } = useSecurityActions();
  const { jobs } = useActivity();
  const { preferences, update, managed } = usePreferences();
  const queryClient = useQueryClient();
  const isWindows = navigator.userAgent.includes("Windows");

  if (scanners.isPending) return <SkeletonRows rows={2} label="Checking for scanners" />;
  const found = scanners.data ?? [];
  const has = (kind: ScannerKind) => found.find((x) => x.kind === kind);
  // A single scanner when one is chosen and installed; otherwise every installed one scans.
  const choice: PreferredScanner = preferences.scanWith !== "all" && has(preferences.scanWith) ? preferences.scanWith : "all";
  const scans = (kind: ScannerKind) => !!has(kind) && (choice === "all" || choice === kind);
  return (
    <section className="scanners" aria-labelledby="scanners-title">
      <div className="scanners-head">
        <h2 id="scanners-title" className="scanners-title">
          Scanners
        </h2>
        <span className="subtle">
          {found.length === 0
            ? "Scanning needs one of these. Both are free and open source."
            : found.length > 1 && choice === "all"
              ? "Both scan, and their findings are joined. Free, open source and run on this machine."
              : "Free, open source and run on this machine. Images never leave it."}
        </span>
        <span className="toolbar-spacer" />
        {found.length > 1 && <span className="subtle" aria-hidden="true">Scan with</span>}
        {found.length > 1 && "scanWith" in managed.locked && <LockTag source={managed.sources.scanWith ?? "your organization's policy"} />}
        {found.length > 1 && (
          <Segmented<PreferredScanner>
            label="Scan with"
            value={choice}
            isDisabled={"scanWith" in managed.locked}
            onChange={(scanWith) => update({ scanWith })}
            options={[{ id: "all", label: "All" }, ...found.map((x) => ({ id: x.kind, label: SCANNERS[x.kind].name }))]}
          />
        )}
      </div>
      <ul className="scanner-list">
        {(Object.keys(SCANNERS) as ScannerKind[]).map((kind) => {
          const s = SCANNERS[kind];
          const here = has(kind);
          const getting = jobs.some((j) => j.title === `Get ${s.name}` && j.status === "running");
          return (
            <li key={kind} className="scanner-row" data-active={scans(kind) || undefined}>
              <ShieldCheck size={18} className="scanner-icon" aria-hidden="true" />
              <div className="scanner-copy">
                <span className="scanner-name">
                  <strong>{s.name}</strong>
                  <span className="subtle">{s.maker}</span>
                  {here && <span className="scanner-tag">{scans(kind) ? "Scans" : "Installed"}</span>}
                </span>
                <span className="muted">{s.strength}</span>
                {here ? (
                  <span className="subtle num">
                    {here.version ? `Version ${here.version} · ` : ""}
                    {here.managed ? "Downloaded by Quayside" : "Installed on this machine"}
                  </span>
                ) : (
                  isWindows && (
                    <span className="scanner-alt">
                      <span className="subtle">Or install it yourself:</span>
                      <code className="mono">winget install {s.winget}</code>
                      <CopyButton value={`winget install ${s.winget}`} label={`Copy the WinGet command for ${s.name}`} />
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
                    label={`Remove Quayside's copy of ${s.name}`}
                    tooltip={`Remove Quayside's copy of ${s.name}`}
                    onPress={() => {
                      // The row updates at once; the list is checked again once the file is gone.
                      queryClient.setQueryData<{ kind: ScannerKind }[]>(["security", "scanners"], (list) => list?.filter((x) => x.kind !== kind));
                      void api.securityUninstall(kind).finally(() => queryClient.invalidateQueries({ queryKey: ["security", "scanners"] }));
                    }}
                  />
                )
              ) : isWindows ? (
                <Button variant={found.length === 0 && kind === "trivy" ? "primary" : "default"} icon={Download} isPending={getting} isDisabled={getting} onPress={() => void install(kind)}>
                  Get {s.name}
                </Button>
              ) : (
                <Button icon={ExternalLink} onPress={() => void openUrl(s.docs)}>
                  How to Install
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
  const specs = [...VULN_COLUMNS.slice(0, 2), ...(joined ? [FOUND_COLUMN] : []), ...VULN_COLUMNS.slice(2), ...(aiOn ? [EXPLAIN_COLUMN] : [])];
  const layout = useColumnLayout("vulnerabilities", specs, rows);
  const columns = layout.columns;
  if (report.isPending) return <SkeletonRows rows={4} label="Loading the security report" />;
  if (!r) {
    return (
      <div className="security-panel">
        {!scanners.data?.length && <ScannerCard />}
        <EmptyState
          art={<ShieldCheck size={36} className="subtle" />}
          title="Not scanned yet"
          actions={
            <Button variant="primary" icon={ShieldCheck} isDisabled={!scanners.data?.length || busy} isPending={busy} onPress={() => scan(reference, imageId)}>
              Scan Image
            </Button>
          }
        >
          A scan lists known vulnerabilities in this image's operating system packages and libraries, by severity, with the version that fixes each one.
        </EmptyState>
      </div>
    );
  }
  const stale = imageId && r.imageId && r.imageId !== imageId;
  return (
    <div className="security-panel">
      <div className="security-head">
        <SeverityCounts summary={r.summary} />
        {r.summary.fixable > 0 && <span className="subtle">{pluralize(r.summary.fixable, "fix", "fixes")} available</span>}
        <span className="toolbar-spacer" />
        <span className="subtle num" title={new Date(r.scannedMs).toLocaleString()}>
          Scanned {new Date(r.scannedMs).toLocaleDateString()} with {scannedWith(runs)}
        </span>
        <Button size="sm" icon={RefreshCw} isPending={busy} isDisabled={busy || !scanners.data?.length} onPress={() => scan(reference, imageId)}>
          Scan Again
        </Button>
      </div>
      {runs
        .filter((x) => x.error)
        .map((x) => (
          <Banner key={x.kind} tone="warn" icon={TriangleExclamationPoint} title={`${SCANNERS[x.kind].name} couldn't finish this scan`}>
            {x.error} The report shows what {scannedWith(runs)} found.
          </Banner>
        ))}
      {stale && (
        <Banner tone="warn" icon={TriangleExclamationPoint} title="This report is for an older version of the image">
          The image changed since it was scanned. Scan it again for current results.
        </Banner>
      )}
      {r.vulnerabilities.length > 0 && (
        <>
          <div className="toolbar" role="search">
            <SearchFilter label="Filter vulnerabilities" value={query} onChange={setQuery} placeholder="Filter by ID, package or summary…" />
            <span className="suggest-row" role="group" aria-label="Show one severity">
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
              query={query}
              onClear={() => {
                setQuery("");
                setOnly(null);
              }}
              clearLabel="Clear Filters"
            />
          ) : (
          <TableFrame ref={layout.ref} {...layout.containerProps}>
            <Table aria-label={`Vulnerabilities in ${reference}`} className="table">
              <TableHeader columns={columns} dependencies={[layout.columnProps]}>
                {(col) => (
                  <SortableColumn id={col.id} {...layout.columnProps(col.id)} className={col.className} allowsSorting={false} isRowHeader={col.id === "id"}>
                    {col.label}
                  </SortableColumn>
                )}
              </TableHeader>
              <TableBody items={rows.map((v, i) => ({ ...v, key: `${v.id}-${v.package}-${i}` }))} dependencies={[columns]}>
                {(v) => (
                  <Row id={v.key} columns={columns} className="react-aria-Row">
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
                                {v.severity[0].toUpperCase() + v.severity.slice(1)}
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
                            <Cell textValue={v.fixed ?? "No fix yet"}>
                              {v.fixed ? <span className="mono">{v.fixed}</span> : <span className="subtle">No fix yet</span>}
                            </Cell>
                          );
                        case "explain":
                          return (
                            <Cell textValue={`Explain ${v.id}`}>
                              <IconButton
                                size="sm"
                                icon={Sparkles}
                                label={`Explain ${v.id} in ${v.package}`}
                                tooltip="Explain"
                                onPress={() =>
                                  openAssist({
                                    label: "Explain",
                                    subject: `${v.id} in ${v.package}`,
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

