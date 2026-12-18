import { NoResults } from "./NoResults";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Download, ExternalLink, RefreshCw, ShieldCheck, Trash, TriangleExclamationPoint } from "lucide-react";
import { useMemo, useState } from "react";
import { Button as AriaButton, Cell, Link, Row, Table, TableBody, TableHeader } from "react-aria-components";
import { api, type Severity, type SeveritySummary } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useActiveKind } from "../lib/engine";
import { pluralize } from "../lib/format";
import { SortableColumn, TableFrame } from "../lib/list";
import { useUi } from "../lib/ui";
import { CopyButton } from "./DetailLayout";
import { Lamp } from "./status";
import { Banner, Button, EmptyState, IconButton, SearchFilter, SkeletonRows } from "./ui";
import { useColumnLayout, type ColumnSpec } from "../lib/columns";

const VULN_COLUMNS: (ColumnSpec & { id: string; label: string; className: string })[] = [
  { id: "id", label: "Vulnerability", className: "", min: 120, max: 220 },
  { id: "severity", label: "Severity", className: "col-sev", min: 88, max: 140 },
  { id: "package", label: "Package", className: "", min: 120, max: 300, hide: 2 },
  { id: "fixed", label: "Fixed In", className: "col-size", min: 72, max: 200, hide: 3 },
  { id: "title", label: "Summary", className: "", min: 160, max: 640, grow: 1, hide: 4 },
];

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

/** Scans run as Activity jobs, so they stream progress, can be cancelled and survive navigation. */
export function useSecurityActions() {
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const { runTask, jobs } = useActivity();
  const { confirm } = useUi();
  const scan = (image: string, imageId: string | null = null) =>
    runTask(engine, `Scan ${image}`, (id, onOutput) => api.securityScan(engine, image, imageId, id, onOutput).then(() => undefined), {
      title: `Scanned ${image}`,
      action: { label: "View Report", href: `/images/${encodeURIComponent(image)}?tab=security` },
      invalidate: ["security"],
    });
  const scanning = (image: string) => jobs.some((j) => j.kind === "task" && j.status === "running" && j.title === `Scan ${image}`);
  const installTrivy = async () => {
    const ok = await confirm({
      title: "Get Trivy?",
      body: "Quayside downloads Trivy, Aqua Security's open source scanner (about 55 MB), from its official GitHub release into Quayside's own folder, and checks it against the published checksum. Nothing is installed system-wide, and you can remove it here at any time.",
      confirmLabel: "Download Trivy",
    });
    if (!ok) return;
    runTask(engine, "Get Trivy", (id, onOutput) => api.securityInstall(id, onOutput), { title: "Trivy is ready", invalidate: [] });
    // The scanner list isn't engine-scoped; refresh it when the download finishes.
    const timer = window.setInterval(() => {
      void queryClient.invalidateQueries({ queryKey: ["security", "scanners"] }).then(() => {
        const list = queryClient.getQueryData<{ kind: string }[]>(["security", "scanners"]);
        if (list?.some((s) => s.kind === "trivy")) window.clearInterval(timer);
      });
    }, 2000);
    window.setTimeout(() => window.clearInterval(timer), 10 * 60_000);
  };
  return { scan, scanning, installTrivy };
}

/** Which scanner Quayside uses, or how to get one. */
export function ScannerCard() {
  const scanners = useScanners();
  const { installTrivy } = useSecurityActions();
  const { jobs } = useActivity();
  const queryClient = useQueryClient();
  const installing = jobs.some((j) => j.title === "Get Trivy" && j.status === "running");
  const first = scanners.data?.[0];
  const isWindows = navigator.userAgent.includes("Windows");

  if (scanners.isPending) return <SkeletonRows rows={1} label="Checking for a scanner" />;
  if (first) {
    return (
      <div className="scanner-card">
        <Lamp spec={{ tone: "ok", label: `${first.kind === "trivy" ? "Trivy" : "Grype"} ${first.version ?? ""}`.trim(), icon: ShieldCheck }} />
        <span className="subtle">{first.managed ? "Downloaded by Quayside" : "Installed on this machine"}</span>
        <span className="toolbar-spacer" />
        {first.managed && (
          <IconButton
            size="sm"
            icon={Trash}
            label="Remove Quayside's copy of Trivy"
            tooltip="Remove Quayside's copy"
            onPress={() => void api.securityUninstall(first.kind).then(() => queryClient.invalidateQueries({ queryKey: ["security", "scanners"] }))}
          />
        )}
      </div>
    );
  }
  return (
    <section className="scanner-card scanner-card-empty" aria-label="Get a scanner">
      <ShieldCheck size={22} className="scanner-icon" aria-hidden="true" />
      <div className="scanner-copy">
        <strong>Scanning needs Trivy or Grype</strong>
        <span className="muted">
          Both are free, open source scanners. Quayside can download Trivy for you, or use either one you install yourself{isWindows ? " with WinGet" : ""}.
        </span>
        {isWindows && (
          <span className="scanner-alt">
            <code className="mono">winget install AquaSecurity.Trivy</code>
            <CopyButton value="winget install AquaSecurity.Trivy" label="Copy the WinGet command" />
          </span>
        )}
      </div>
      <span className="toolbar-spacer" />
      {isWindows ? (
        <Button variant="primary" icon={Download} isPending={installing} isDisabled={installing} onPress={() => void installTrivy()}>
          Get Trivy
        </Button>
      ) : (
        <Button icon={ExternalLink} onPress={() => void openUrl("https://trivy.dev/latest/getting-started/installation/")}>
          How to Install
        </Button>
      )}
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

  const layout = useColumnLayout("vulnerabilities", VULN_COLUMNS, rows);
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
          Scanned {new Date(r.scannedMs).toLocaleDateString()} with {r.scanner === "trivy" ? "Trivy" : "Grype"} {r.scannerVersion ?? ""}
        </span>
        <Button size="sm" icon={RefreshCw} isPending={busy} isDisabled={busy || !scanners.data?.length} onPress={() => scan(reference, imageId)}>
          Scan Again
        </Button>
      </div>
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
                              {v.url ? (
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
                        case "fixed":
                          return (
                            <Cell textValue={v.fixed ?? "No fix yet"}>
                              {v.fixed ? <span className="mono">{v.fixed}</span> : <span className="subtle">No fix yet</span>}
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

