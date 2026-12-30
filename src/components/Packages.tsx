import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import { save } from "@tauri-apps/plugin-dialog";
import { openUrl, revealItemInDir } from "@tauri-apps/plugin-opener";
import { Download, ExternalLink, FileDown, Package, PackageSearch, RefreshCw, Trash } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { Button as AriaButton, Link } from "react-aria-components";
import { api, type ImagePackage, type SbomFormat } from "../lib/api";
import { useActivity, useJobs } from "../lib/activity";
import { useActiveKind } from "../lib/engine";
import { formatDateTime, formatRelative } from "../lib/format";
import { T, useT } from "../lib/i18n";
import { countTypes, packageRows, packageType, type PackageRow } from "../lib/packages";
import { useUi } from "../lib/ui";
import { CopyButton } from "./DetailLayout";
import { NoResults } from "./NoResults";
import { ActionMenu, Button, EmptyState, IconButton, SearchFilter, SkeletonRows } from "./ui";

// i18n-ignore-start: a tool and its maker's names, its WinGet id and its docs
const SYFT = {
  name: "Syft",
  maker: "Anchore",
  winget: "Anchore.Syft",
  docs: "https://github.com/anchore/syft#installation",
};
// i18n-ignore-end

const EXPORTS: { id: Exclude<SbomFormat, "syft">; label: string; ext: string; filter: string }[] = [
  { id: "cyclonedx", label: "CycloneDX JSON", ext: "cdx.json", filter: "CycloneDX JSON" },
  { id: "spdx", label: "SPDX JSON", ext: "spdx.json", filter: "SPDX JSON" },
];

const fileSafe = (reference: string) => reference.replace(/[\\/:*?"<>|@]+/g, "-");
const ROW = 34;
const GROUP_ROW = 30;
const HEAD = 32;

/** Images whose packages are on screen; listing them finishes without a toast. */
const watching = new Map<string, number>();
const listJobs = new Map<string, string>();
let syftJob: string | null = null;

function useWatching(imageId: string) {
  useEffect(() => {
    watching.set(imageId, (watching.get(imageId) ?? 0) + 1);
    return () => {
      const left = (watching.get(imageId) ?? 1) - 1;
      if (left > 0) watching.set(imageId, left);
      else watching.delete(imageId);
    };
  }, [imageId]);
}

export function useSbomTool() {
  return useQuery({ queryKey: ["sbom", "tool"], queryFn: api.sbomTool, staleTime: 60_000 });
}

/** Getting Syft runs as an Activity job, like the scanners. */
export function useSyftInstall() {
  const t = useT();
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const { runTask } = useActivity();
  const { confirm } = useUi();
  const getting = useJobs((jobs) => jobs.some((j) => j.id === syftJob && j.status === "running"));
  const install = async () => {
    const ok = await confirm({
      title: t("imagePackages.syft.confirmTitle", "Get Syft?"),
      body: t("imagePackages.syft.confirmBody", "Quayside downloads Syft, Anchore's open source SBOM tool (about 30 MB), from its official GitHub release into Quayside's own folder, and checks it against the published checksum. Nothing is installed system-wide, and you can remove it from the Security page at any time."),
      confirmLabel: t("imagePackages.syft.download", "Download Syft"),
    });
    if (!ok) return;
    runTask(engine, t("imagePackages.syft.get", "Get Syft"), (id, onOutput) => ((syftJob = id), api.sbomInstall(id, onOutput)), {
      title: t("imagePackages.syft.ready", "Syft is ready"),
      invalidate: [],
      // The tool isn't engine-scoped, so it's refreshed by its own key once the job is done.
      after: () => void queryClient.invalidateQueries({ queryKey: ["sbom", "tool"] }),
    });
  };
  return { install, getting };
}

/** Syft on the Security page: what it is, whether it's here, and Quayside's copy to remove. */
export function SyftCard() {
  const t = useT();
  const tool = useSbomTool();
  const { install, getting } = useSyftInstall();
  const queryClient = useQueryClient();
  // i18n-ignore: a user agent token
  const isWindows = navigator.userAgent.includes("Windows");
  if (tool.isPending) return null;
  const here = tool.data;
  return (
    <section className="scanners" aria-labelledby="sbom-tool-title">
      <div className="scanners-head">
        <h2 id="sbom-tool-title" className="scanners-title">
          {t("imagePackages.card.title", "Packages and SBOMs")}
        </h2>
        <span className="subtle">{t("imagePackages.card.intro", "Lists what's installed in an image and writes its SBOM. Grype scans then read the SBOM instead of the image.")}</span>
      </div>
      <ul className="scanner-list">
        <li className="scanner-row">
          <Package size={18} className="scanner-icon" aria-hidden="true" />
          <div className="scanner-copy">
            <span className="scanner-name">
              <strong>{SYFT.name}</strong>
              <span className="subtle">{SYFT.maker}</span>
              {here && <span className="scanner-tag">{t("imagePackages.card.installed", "Installed")}</span>}
            </span>
            <span className="muted">{t("imagePackages.card.about", "Finds OS packages (apk, dpkg, rpm) and language packages (npm, pip, NuGet, Go, Cargo, Maven and more), and writes CycloneDX and SPDX SBOMs.")}</span>
            {here ? (
              <span className="subtle num">
                {here.version ? `${t("imagePackages.card.version", "Version {{version}}", { version: here.version })} · ` : ""}
                {here.managed ? t("imagePackages.card.managed", "Downloaded by Quayside") : t("imagePackages.card.local", "Installed on this machine")}
              </span>
            ) : (
              isWindows && (
                <span className="scanner-alt">
                  <span className="subtle">{t("imagePackages.card.orInstall", "Or install it yourself:")}</span>
                  {/* i18n-ignore: a command */}
                  <code className="mono">winget install {SYFT.winget}</code>
                  <CopyButton value={`winget install ${SYFT.winget}`} label={t("imagePackages.card.copyWinget", "Copy the WinGet command for Syft")} />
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
                label={t("imagePackages.card.remove", "Remove Quayside's copy of Syft")}
                tooltip={t("imagePackages.card.remove", "Remove Quayside's copy of Syft")}
                onPress={() => void api.sbomUninstall().then(() => queryClient.invalidateQueries({ queryKey: ["sbom", "tool"] }))}
              />
            )
          ) : isWindows ? (
            <Button icon={Download} isPending={getting} isDisabled={getting} onPress={() => void install()}>
              {t("imagePackages.syft.get", "Get Syft")}
            </Button>
          ) : (
            <Button icon={ExternalLink} onPress={() => void openUrl(SYFT.docs)}>
              {t("imagePackages.howToInstall", "How to Install")}
            </Button>
          )}
        </li>
      </ul>
    </section>
  );
}

/** Lists an image's packages with Syft as an Activity job: the same job from the Packages tab and Compare. */
export function useListPackages(reference: string, imageId: string) {
  const t = useT();
  const engine = useActiveKind();
  const { runTask } = useActivity();
  const title = t("imagePackages.list.job", "List packages in {{reference}}", { reference });
  const busy = useJobs((jobs) => jobs.some((j) => j.kind === "task" && j.status === "running" && j.id === listJobs.get(reference)));
  useWatching(imageId);
  const generate = () =>
    runTask(engine, title, (id, onOutput) => (listJobs.set(reference, id), api.imagePackagesGenerate(engine, reference, imageId, id, onOutput).then(() => undefined)), {
      title: t("imagePackages.list.done", "Listed packages in {{reference}}", { reference }),
      action: { label: t("imagePackages.list.view", "View Packages"), href: `/images/${encodeURIComponent(reference)}?tab=packages` },
      invalidate: ["packages"],
      quiet: () => (watching.get(imageId) ?? 0) > 0 && document.visibilityState === "visible",
    });
  return { generate, busy };
}

/** An image's packages: its OS release, then every package grouped by type, filterable, with SBOM export. */
export function ImagePackages({ reference, imageId }: { reference: string; imageId: string }) {
  const t = useT();
  const engine = useActiveKind();
  const tool = useSbomTool();
  const { install, getting } = useSyftInstall();
  const { notify } = useActivity();
  const report = useQuery({ queryKey: [engine, "packages", imageId], queryFn: () => api.imagePackages(engine, imageId), staleTime: 0 });
  const [query, setQuery] = useState("");
  const [only, setOnly] = useState<string | null>(null);
  const { generate, busy } = useListPackages(reference, imageId);
  const r = report.data;
  // t: types are in order of their names, which are in the window's language.
  const types = useMemo(() => countTypes(r?.packages ?? []), [r, t]);
  const rows = useMemo(() => packageRows(r?.packages ?? [], query, only), [r, query, only, t]);
  // i18n-ignore: a user agent token
  const isWindows = navigator.userAgent.includes("Windows");

  const exportSbom = async (format: (typeof EXPORTS)[number]) => {
    const path = await save({ title: t("imagePackages.export.dialogTitle", "Save the SBOM for {{reference}}", { reference }), defaultPath: `${fileSafe(reference)}.${format.ext}`, filters: [{ name: format.filter, extensions: ["json"] }] });
    if (!path) return;
    try {
      await api.sbomExport(engine, imageId, format.id, path);
      notify({ tone: "ok", title: t("imagePackages.export.saved", "Saved the {{format}} SBOM", { format: format.label }), action: { label: t("imagePackages.export.showInFolder", "Show in Folder"), run: () => void revealItemInDir(path) } }, "success");
    } catch (error) {
      notify({ tone: "danger", title: t("imagePackages.export.failed", "Couldn't save the SBOM"), description: (error as { message?: string }).message }, "failure");
    }
  };

  if (report.isPending || tool.isPending) return <SkeletonRows rows={4} label={t("imagePackages.loading", "Loading packages")} />;
  if (!r) {
    const hasTool = !!tool.data;
    return (
      <EmptyState
        art={<PackageSearch size={36} className="subtle" />}
        title={t("imagePackages.notListed.title", "Packages not listed yet")}
        actions={
          hasTool ? (
            <Button variant="primary" icon={PackageSearch} isPending={busy} isDisabled={busy} onPress={generate}>
              {t("imagePackages.notListed.list", "List Packages")}
            </Button>
          ) : isWindows ? (
            <Button variant="primary" icon={Download} isPending={getting} isDisabled={getting} onPress={() => void install()}>
              {t("imagePackages.syft.get", "Get Syft")}
            </Button>
          ) : (
            <Button icon={ExternalLink} onPress={() => void openUrl(SYFT.docs)}>
              {t("imagePackages.howToInstallSyft", "How to Install Syft")}
            </Button>
          )
        }
      >
        {hasTool
          ? t("imagePackages.notListed.withTool", "Syft reads the image on this PC and lists its OS release, OS packages and language packages, and saves an SBOM you can export. Grype scans of this image then read the SBOM instead.")
          : t("imagePackages.notListed.withoutTool", "Listing packages uses Syft, Anchore's free, open source SBOM tool. Quayside downloads it into its own folder and checks it against the published checksum.")}
      </EmptyState>
    );
  }

  const os = r.os;
  const osCount = r.packages.filter((p) => packageType(p.type).os).length;
  return (
    <div className="packages-panel">
      <div className="security-head">
        {os ? (
          <span className="packages-os">
            <strong>{os.prettyName ?? [os.name ?? os.id, os.version].filter(Boolean).join(" ")}</strong>
            <span className="subtle mono" translate="no">
              {[os.id, os.version, os.codename].filter(Boolean).join(" ")}
            </span>
            {os.homeUrl && /^https?:\/\//.test(os.homeUrl) && (
              <Link className="link" onPress={() => void openUrl(os.homeUrl!)} aria-label={t("imagePackages.os.website", "Open {{name}}'s website", { name: os.name ?? os.id })}>
                {t("imagePackages.os.websiteLink", "Website")}
              </Link>
            )}
          </span>
        ) : (
          <span className="subtle">{t("imagePackages.os.none", "No OS release found (a scratch or distroless image)")}</span>
        )}
        <span className="subtle num">
          {t("imagePackages.count", { one: "{{count}} package", other: "{{count}} packages" }, { count: r.packages.length })}
          {osCount > 0 && osCount < r.packages.length ? ` · ${t("imagePackages.fromOs", "{{number}} from the OS", { number: String(osCount) })}` : ""}
        </span>
        <span className="toolbar-spacer" />
        <span className="subtle num" title={formatDateTime(r.generatedMs / 1000)}>
          {t("imagePackages.listed", "Listed {{when}} with Syft {{version}}", { when: formatRelative(r.generatedMs / 1000), version: r.syftVersion ?? "" })}
        </span>
        <Button size="sm" icon={RefreshCw} isPending={busy} isDisabled={busy || !tool.data} onPress={generate}>
          {t("imagePackages.listAgain", "List Again")}
        </Button>
        <ActionMenu
          label={t("imagePackages.export.label", "Export SBOM")}
          actions={EXPORTS.map((f) => ({ id: f.id, label: f.label, icon: FileDown }))}
          onAction={(id) => void exportSbom(EXPORTS.find((f) => f.id === id)!)}
          trigger={
            <AriaButton className="btn btn-sm" aria-label={t("imagePackages.export.label", "Export SBOM")}>
              <FileDown size={14} aria-hidden="true" />
              <span className="btn-label">{t("imagePackages.export.label", "Export SBOM")}</span>
            </AriaButton>
          }
        />
      </div>
      {r.packages.length === 0 ? (
        <EmptyState art={<Package size={36} className="subtle" />} title={t("imagePackages.empty.title", "No packages found")}>
          {t("imagePackages.empty.body", "Syft found no OS or language packages in this image. Images built from scratch often have none.")}
        </EmptyState>
      ) : (
        <>
          <div className="toolbar" role="search">
            <SearchFilter label={t("imagePackages.filter.label", "Filter packages")} value={query} onChange={setQuery} placeholder={t("imagePackages.filter.placeholder", "Filter packages…")} />
            {types.length > 1 && (
              <span className="suggest-row" role="group" aria-label={t("imagePackages.filter.types", "Show one type")}>
                {types.map((t) => (
                  <AriaButton key={t.type} className="suggest-chip" aria-pressed={only === t.type} onPress={() => setOnly(only === t.type ? null : t.type)}>
                    {packageType(t.type).label} · {t.count}
                  </AriaButton>
                ))}
              </span>
            )}
          </div>
          {rows.length === 0 ? (
            <NoResults
              what="packages"
              fact={query.trim() ? <T id="imagePackages.noResults.query" message="No packages match “{{query}}”." values={{ query: <span className="no-results-query">{query.trim()}</span> }} /> : t("imagePackages.noResults.filters", "No packages match these filters.")}
              query={query}
              onClear={() => {
                setQuery("");
                setOnly(null);
              }}
              clearLabel={t("imagePackages.filter.clear", "Clear Filters")}
            />
          ) : (
            <PackageList rows={rows} label={t("imagePackages.table.label", "Packages in {{reference}}", { reference })} layers={r.layers} />
          )}
        </>
      )}
    </div>
  );
}

function FoundIn({ pkg, layers }: { pkg: ImagePackage; layers: number }) {
  const t = useT();
  if (!pkg.path && !pkg.layer) return <span className="subtle">—</span>;
  return (
    <span className="pkg-found" title={[pkg.path, pkg.layer ? t("imagePackages.foundIn.layerOf", "layer {{layer}} of {{layers}}", { layer: pkg.layer, layers }) : null].filter(Boolean).join(", ")}>
      {pkg.path && (
        <span className="mono truncate" translate="no">
          {pkg.path}
        </span>
      )}
      {pkg.layer ? <span className="pkg-layer num">{t("imagePackages.foundIn.layer", "Layer {{layer}}", { layer: pkg.layer })}</span> : null}
    </span>
  );
}

/** Thousands of rows stay quick: only what's on screen is rendered. */
function PackageList({ rows, label, layers }: { rows: PackageRow[]; label: string; layers: number }) {
  const t = useT();
  const scroller = useRef<HTMLDivElement>(null);
  // Row heights are set for a 16px root; the text size setting (and zoom) scales them.
  const scale = parseFloat(getComputedStyle(document.documentElement).fontSize) / 16 || 1;
  const virtual = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scroller.current,
    estimateSize: (i) => (rows[i].kind === "group" ? GROUP_ROW : ROW) * scale,
    overscan: 12,
    scrollMargin: HEAD * scale,
  });
  useEffect(() => virtual.measure(), [scale, virtual]);
  return (
    <div ref={scroller} className="pkg-list" role="table" aria-label={label} aria-rowcount={rows.length + 1} tabIndex={0}>
      <div className="pkg-row pkg-head" role="row" aria-rowindex={1}>
        <span role="columnheader">{t("imagePackages.table.name", "Name")}</span>
        <span role="columnheader">{t("imagePackages.table.version", "Version")}</span>
        <span role="columnheader">{t("imagePackages.table.license", "License")}</span>
        <span role="columnheader">{t("imagePackages.table.foundIn", "Found In")}</span>
      </div>
      <div className="pkg-canvas" role="rowgroup" style={{ blockSize: `${virtual.getTotalSize()}px` }}>
        {virtual.getVirtualItems().map((item) => {
          const row = rows[item.index];
          const style = { transform: `translateY(${item.start - HEAD * scale}px)`, blockSize: `${item.size}px` };
          if (row.kind === "group") {
            return (
              <div key={`g-${row.type}`} className="pkg-group" role="row" aria-rowindex={item.index + 2} style={style}>
                <span role="rowheader" aria-colspan={4}>
                  <strong>{packageType(row.type).label}</strong> <span className="subtle num">{row.count}</span>
                </span>
              </div>
            );
          }
          const p = row.pkg;
          return (
            <div key={`p-${item.index}`} className="pkg-row" role="row" aria-rowindex={item.index + 2} style={style}>
              <span role="cell" className="truncate" translate="no" title={p.purl ?? p.name}>
                {p.name}
              </span>
              <span role="cell" className="mono truncate" translate="no" title={p.version}>
                {p.version || <span className="subtle">—</span>}
              </span>
              <span role="cell" className="truncate muted" title={p.licenses.join(", ")}>
                {p.licenses.length ? p.licenses.join(", ") : <span className="subtle">—</span>}
              </span>
              <span role="cell" className="pkg-found-cell">
                <FoundIn pkg={p} layers={layers} />
              </span>
            </div>
          );
        })}
      </div>
    </div>
  );
}
