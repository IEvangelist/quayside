import { useQuery } from "@tanstack/react-query";
import { Ellipsis, LoaderCircle, RefreshCw, ShieldCheck, ShieldAlert, Wrench } from "lucide-react";
import { useMemo, useState } from "react";
import { Button as AriaButton, Cell, Link, Row, Table, TableBody, TableHeader } from "react-aria-components";
import { useNavigate } from "react-router";
import { ContainerArt } from "../components/art";
import { ListStates } from "../components/ListStates";
import { ScannerCard, scannedWith, scanRuns, SeverityCounts, useScanners, useSecurityActions } from "../components/Security";
import { SyftCard } from "../components/Packages";
import { ActionMenu, Button, EmptyState, IconButton, SearchFilter } from "../components/ui";
import { RefreshButton } from "../components/RefreshButton";
import { api, type Image, type ScanReport } from "../lib/api";
import { useActiveKind } from "../lib/engine";
import { formatBytes, formatCount, formatDateTime, formatRelative } from "../lib/format";
import { T, useT, type Translate } from "../lib/i18n";
import { matches, SortableColumn, sortBy, useListState, TableFrame } from "../lib/list";
import { useLatestMethods } from "../lib/latestMethods";
import { useImages } from "../lib/queries";
import { imageReference } from "./ImageDetail";
import { useColumnLayout, type ColumnSpec } from "../lib/columns";
import { PageHeading } from "../components/PageHeading";
import { DocsButton } from "../components/DocsButton";

function securityColumns(t: Translate): (ColumnSpec & { id: string; label: string; className: string })[] {
  return [
    { id: "image", label: t("security.page.columns.image", "Image"), className: "", min: 150, max: 300, grow: 1 },
    { id: "risk", label: t("security.page.columns.risk", "Vulnerabilities"), className: "col-risk", min: 196, max: 300, grow: 1 },
    { id: "fixable", label: t("security.page.columns.fixable", "Fixable"), className: "", min: 72, max: 120, hide: 2 },
    { id: "used", label: t("security.page.columns.used", "In Use"), className: "", min: 88, max: 140, hide: 4 },
    { id: "scanned", label: t("security.page.columns.scanned", "Scanned"), className: "col-created", min: 104, hide: 3 },
    { id: "scanner", label: t("security.page.columns.scanner", "Scanner"), className: "", min: 88, max: 260, hide: 6 },
    { id: "size", label: t("security.page.columns.size", "Size"), className: "col-size", min: 64, hide: 5, keep: true },
    { id: "actions", label: t("security.page.columns.actions", "Actions"), className: "col-actions", fixed: true },
  ];
}

/** "ghcr.io/owner/app:1.2" → name "owner/app", tag "1.2", registry "ghcr.io". Docker Hub has no registry shown. */
function splitReference(reference: string) {
  const at = reference.lastIndexOf(":");
  const slash = reference.lastIndexOf("/");
  const [path, tag] = at > slash ? [reference.slice(0, at), reference.slice(at + 1)] : [reference, "latest"];
  const first = path.split("/")[0];
  const hasRegistry = path.includes("/") && (first.includes(".") || first.includes(":") || first === "localhost");
  return { name: hasRegistry ? path.slice(first.length + 1) : path.replace(/^library\//, ""), tag, registry: hasRegistry ? first : null };
}

/** A ranking key: critical first, then high, medium, low; unscanned last. */
const risk = (r: ScanReport | undefined) => (r ? r.summary.critical * 1e9 + r.summary.high * 1e6 + r.summary.medium * 1e3 + r.summary.low : -1);

/** Every image on the engine with its latest scan, riskiest first. */
export function SecurityPage() {
  const t = useT();
  const engine = useActiveKind();
  const navigate = useNavigate();
  const images = useImages();
  const scanners = useScanners();
  const reports = useQuery({ queryKey: [engine, "security"], queryFn: () => api.securityReports(engine), staleTime: 0 });
  const { scan, scanning } = useSecurityActions();
  const list = useListState<"image" | "risk" | "fixable" | "used" | "scanned" | "scanner" | "size">({ sort: "risk", direction: "descending" });
  const [now] = useState(() => Date.now());
  const canScan = !!scanners.data?.length;

  const rows = useMemo(() => {
    const byImage = new Map((reports.data ?? []).map((r) => [r.image, r]));
    return (images.data ?? [])
      .map((i) => ({ image: i, reference: imageReference(i), report: undefined as ScanReport | undefined }))
      .filter((x): x is { image: Image; reference: string; report: ScanReport | undefined } => !!x.reference && !x.reference.includes("<none>"))
      .map((x) => ({ ...x, report: byImage.get(x.reference) }));
  }, [images.data, reports.data]);

  const visible = useMemo(
    () =>
      sortBy(
        rows.filter((r) => matches(list.query, r.reference)),
        list.sort,
        {
          image: (r) => r.reference,
          risk: (r) => risk(r.report),
          fixable: (r) => r.report?.summary.fixable ?? null,
          used: (r) => r.image.containers ?? 0,
          scanned: (r) => r.report?.scannedMs ?? null,
          scanner: (r) => (r.report ? scannedWith(scanRuns(r.report)) : null),
          size: (r) => r.image.sizeBytes,
        },
      ),
    [rows, list.query, list.sort],
  );

  const scanned = rows.filter((r) => r.report);
  const totals = scanned.reduce(
    (t, r) => ({
      critical: t.critical + r.report!.summary.critical,
      high: t.high + r.report!.summary.high,
      medium: t.medium + r.report!.summary.medium,
      low: t.low + r.report!.summary.low,
      unknown: t.unknown + r.report!.summary.unknown,
      fixable: t.fixable + r.report!.summary.fixable,
    }),
    { critical: 0, high: 0, medium: 0, low: 0, unknown: 0, fixable: 0 },
  );

  const scanAll = () => {
    for (const r of rows) if (!scanning(r.reference)) scan(r.reference, r.image.id);
  };

  const specs = useMemo(() => securityColumns(t), [t]);
  const layout = useColumnLayout("security", specs, visible);
  const columns = layout.columns;
  const items = useMemo(() => visible.map((r) => ({ ...r, id: r.reference })), [visible]);
  // Rows React Aria keeps call the latest `scan`, and render again when an image starts or stops scanning.
  const rowActions = useLatestMethods({ scan });
  const scanningKey = visible.filter((r) => scanning(r.reference)).map((r) => r.reference).join("\n");
  return (
    <div className="page">
      <header className="page-header">
        <div className="page-title">
          <PageHeading icon="security">{t("security.page.title", "Security")}</PageHeading>
          {images.data && (
            <span className="page-meta">
              {t("security.page.scanned", { one: "{{scanned}} of {{count}} image scanned", other: "{{scanned}} of {{count}} images scanned" }, { count: rows.length, scanned: scanned.length })}
            </span>
          )}
        </div>
        <div className="header-actions">
          <RefreshButton list="images" />
          <DocsButton />
          <Button variant="primary" icon={ShieldCheck} isDisabled={!canScan || rows.length === 0} onPress={scanAll}>
            {t("security.page.scanAll", "Scan All")}
          </Button>
        </div>
      </header>

      <ScannerCard />
      <SyftCard />

      {scanned.length > 0 && (
        <section className="security-totals" aria-label={t("security.page.totals.label", "Across scanned images")}>
          <SeverityCounts summary={totals} />
          {totals.fixable > 0 && (
            <span className="subtle">
              {t(
                "security.page.totals.fixable",
                { one: "{{count}} fix available across {{images}}", other: "{{count}} fixes available across {{images}}" },
                { count: totals.fixable, images: t("security.page.totals.images", { one: "{{count}} image", other: "{{count}} images" }, { count: scanned.length }) },
              )}
            </span>
          )}
        </section>
      )}

      {rows.length > 0 && (
        <div className="toolbar" role="search">
          <SearchFilter label={t("security.page.filter.label", "Filter images")} value={list.query} onChange={list.setQuery} placeholder={t("security.page.filter.placeholder", "Filter images…")} />
        </div>
      )}

      <div ref={layout.ref} style={{ minWidth: 0 }}>
        <ListStates
          what="images"
          loading={t("security.page.list.loading", "Loading images")}
          failed={(engine) => t("security.page.list.failed", { named: "Couldn't list images from {{engine}}", other: "Couldn't list images from the engine" }, { select: engine ? "named" : "other", engine: engine ?? "" })}
          fact={list.query.trim() ? <T id="security.page.list.noResults.query" message="No images match “{{query}}”." values={{ query: <span className="no-results-query">{list.query.trim()}</span> }} /> : t("security.page.list.noResults.filters", "No images match these filters.")}
          isPending={images.isPending}
          error={images.error}
          refetch={() => void images.refetch()}
          isRefetching={images.isRefetching}
          total={rows.length}
          shown={visible.length}
          onClearFilters={list.clear}
          query={list.query}
          empty={
            <EmptyState art={<ContainerArt />} title={t("security.page.list.empty.title", "No images to scan")}>
              {t("security.page.list.empty.body", "Pull or build an image, then scan it here for known vulnerabilities.")}
            </EmptyState>
          }
        >
          <TableFrame {...layout.containerProps} rows={items.length}>
            <Table
              aria-label={t("security.page.list.label", "Images and their vulnerabilities")}
              className="table"
              sortDescriptor={list.sort}
              onSortChange={list.setSort}
              onRowAction={(key) => navigate(`/images/${encodeURIComponent(String(key))}?tab=security`)}
            >
              <TableHeader columns={columns} dependencies={[layout.columnProps]}>
                {(col) => (
                  <SortableColumn id={col.id} {...layout.columnProps(col.id)} className={col.className} allowsSorting={col.id !== "actions"} isRowHeader={col.id === "image"}>
                    {col.id === "actions" ? <span className="visually-hidden">{col.label}</span> : col.label}
                  </SortableColumn>
                )}
              </TableHeader>
              <TableBody items={items} dependencies={[columns, scanningKey, canScan, t]}>
                {(r) => {
                  const busy = scanning(r.reference);
                  return (
                    <Row id={r.reference} columns={columns} className="react-aria-Row" dependencies={[busy, canScan, t]}>
                      {(col) => {
                        switch (col.id) {
                          case "image": {
                            const ref = splitReference(r.reference);
                            return (
                              <Cell textValue={r.reference}>
                                <span className="cell-primary" title={r.reference}>
                                  <Link className="cell-title cell-link mono" href={`/images/${encodeURIComponent(r.reference)}?tab=security`} translate="no">
                                    {ref.name}
                                    <span className="sec-tag">:{ref.tag}</span>
                                  </Link>
                                  <span className="cell-sub mono" translate="no">
                                    {/* i18n-ignore: a registry's name */}
                                    {ref.registry ?? "Docker Hub"}
                                  </span>
                                </span>
                              </Cell>
                            );
                          }
                          case "fixable":
                            return (
                              <Cell>
                                {r.report ? (
                                  r.report.summary.fixable > 0 ? (
                                    <span className="sec-fixable num">
                                      <Wrench size={12} aria-hidden="true" /> {formatCount(r.report.summary.fixable)}
                                    </span>
                                  ) : (
                                    <span className="subtle num">0</span>
                                  )
                                ) : (
                                  <span className="subtle">—</span>
                                )}
                              </Cell>
                            );
                          case "used": {
                            const n = r.image.containers ?? 0;
                            const used = n ? t("security.page.row.containers", { one: "{{count}} container", other: "{{count}} containers" }, { count: n }) : t("security.page.row.unused", "Unused");
                            return (
                              <Cell textValue={used}>
                                {n ? <span className="num">{used}</span> : <span className="subtle">{used}</span>}
                              </Cell>
                            );
                          }
                          case "scanner":
                            return (
                              <Cell>
                                {r.report ? <span className="muted">{scannedWith(scanRuns(r.report))}</span> : <span className="subtle">—</span>}
                              </Cell>
                            );
                          case "risk":
                            return (
                              <Cell textValue={r.report ? t("security.page.row.status.scanned", "scanned") : t("security.page.row.status.notScanned", "not scanned")}>
                                {busy ? (
                                  <span className="subtle">{t("security.page.row.scanning", "Scanning…")}</span>
                                ) : r.report ? (
                                  <SeverityCounts summary={r.report.summary} compact />
                                ) : (
                                  <span className="subtle">
                                    <ShieldAlert size={13} aria-hidden="true" /> {t("security.page.row.notScanned", "Not scanned")}
                                  </span>
                                )}
                              </Cell>
                            );
                          case "scanned":
                            return (
                              <Cell>
                                <span className="muted num" title={r.report ? formatDateTime(r.report.scannedMs / 1000) : undefined}>
                                  {r.report ? formatRelative(r.report.scannedMs / 1000, now) : "—"}
                                </span>
                              </Cell>
                            );
                          case "size":
                            return (
                              <Cell>
                                <span className="muted num">{formatBytes(r.image.sizeBytes)}</span>
                              </Cell>
                            );
                          default:
                            return (
                              <Cell>
                                <span className="cell-actions">
                                  <IconButton
                                    size="sm"
                                    icon={busy ? LoaderCircle : r.report ? RefreshCw : ShieldCheck}
                                    label={r.report ? t("security.page.row.rescanImage", "Rescan {{image}}", { image: r.reference }) : t("security.page.row.scanImage", "Scan {{image}}", { image: r.reference })}
                                    tooltip={busy ? t("security.page.row.scanning", "Scanning…") : r.report ? t("security.page.row.rescan", "Rescan") : t("security.page.row.scan", "Scan")}
                                    isDisabled={!canScan || busy}
                                    onPress={() => rowActions.scan(r.reference, r.image.id)}
                                  />
                                  <ActionMenu
                                    label={t("security.page.row.actions", "Actions for {{image}}", { image: r.reference })}
                                    actions={[{ id: "open", label: t("security.page.row.viewReport", "View Report"), icon: ShieldCheck }]}
                                    onAction={() => navigate(`/images/${encodeURIComponent(r.reference)}?tab=security`)}
                                    trigger={
                                      <AriaButton className="btn btn-icon btn-quiet btn-sm" aria-label={t("security.page.row.more", "More actions for {{image}}", { image: r.reference })}>
                                        <Ellipsis size={16} aria-hidden="true" />
                                      </AriaButton>
                                    }
                                  />
                                </span>
                              </Cell>
                            );
                        }
                      }}
                    </Row>
                  );
                }}
              </TableBody>
            </Table>
          </TableFrame>
        </ListStates>
      </div>
    </div>
  );
}
