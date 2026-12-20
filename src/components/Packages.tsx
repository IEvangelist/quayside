import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import { save } from "@tauri-apps/plugin-dialog";
import { openUrl, revealItemInDir } from "@tauri-apps/plugin-opener";
import { Download, ExternalLink, FileDown, Package, PackageSearch, RefreshCw, Trash } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { Button as AriaButton, Link } from "react-aria-components";
import { api, type ImagePackage, type SbomFormat } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useActiveKind } from "../lib/engine";
import { formatDateTime, formatRelative, pluralize } from "../lib/format";
import { countTypes, packageRows, packageType, type PackageRow } from "../lib/packages";
import { useUi } from "../lib/ui";
import { CopyButton } from "./DetailLayout";
import { NoResults } from "./NoResults";
import { ActionMenu, Button, EmptyState, IconButton, SearchFilter, SkeletonRows } from "./ui";

const SYFT = {
  name: "Syft",
  maker: "Anchore",
  size: "about 30 MB",
  winget: "Anchore.Syft",
  docs: "https://github.com/anchore/syft#installation",
};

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
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const { runTask, jobs } = useActivity();
  const { confirm } = useUi();
  const getting = jobs.some((j) => j.title === "Get Syft" && j.status === "running");
  const install = async () => {
    const ok = await confirm({
      title: "Get Syft?",
      body: `Quayside downloads Syft, ${SYFT.maker}'s open source SBOM tool (${SYFT.size}), from its official GitHub release into Quayside's own folder, and checks it against the published checksum. Nothing is installed system-wide, and you can remove it from the Security page at any time.`,
      confirmLabel: "Download Syft",
    });
    if (!ok) return;
    runTask(engine, "Get Syft", (id, onOutput) => api.sbomInstall(id, onOutput), { title: "Syft is ready", invalidate: [] });
    // The tool isn't engine-scoped; refresh it when the download finishes.
    const timer = window.setInterval(() => {
      void queryClient.invalidateQueries({ queryKey: ["sbom", "tool"] }).then(() => {
        if (queryClient.getQueryData(["sbom", "tool"])) window.clearInterval(timer);
      });
    }, 2000);
    window.setTimeout(() => window.clearInterval(timer), 10 * 60_000);
  };
  return { install, getting };
}

/** Syft on the Security page: what it is, whether it's here, and Quayside's copy to remove. */
export function SyftCard() {
  const tool = useSbomTool();
  const { install, getting } = useSyftInstall();
  const queryClient = useQueryClient();
  const isWindows = navigator.userAgent.includes("Windows");
  if (tool.isPending) return null;
  const here = tool.data;
  return (
    <section className="scanners" aria-labelledby="sbom-tool-title">
      <div className="scanners-head">
        <h2 id="sbom-tool-title" className="scanners-title">
          Packages and SBOMs
        </h2>
        <span className="subtle">Lists what's installed in an image and writes its SBOM. Grype scans then read the SBOM instead of the image.</span>
      </div>
      <ul className="scanner-list">
        <li className="scanner-row">
          <Package size={18} className="scanner-icon" aria-hidden="true" />
          <div className="scanner-copy">
            <span className="scanner-name">
              <strong>{SYFT.name}</strong>
              <span className="subtle">{SYFT.maker}</span>
              {here && <span className="scanner-tag">Installed</span>}
            </span>
            <span className="muted">Finds OS packages (apk, dpkg, rpm) and language packages (npm, pip, NuGet, Go, Cargo, Maven and more), and writes CycloneDX and SPDX SBOMs.</span>
            {here ? (
              <span className="subtle num">
                {here.version ? `Version ${here.version} · ` : ""}
                {here.managed ? "Downloaded by Quayside" : "Installed on this machine"}
              </span>
            ) : (
              isWindows && (
                <span className="scanner-alt">
                  <span className="subtle">Or install it yourself:</span>
                  <code className="mono">winget install {SYFT.winget}</code>
                  <CopyButton value={`winget install ${SYFT.winget}`} label="Copy the WinGet command for Syft" />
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
                label="Remove Quayside's copy of Syft"
                tooltip="Remove Quayside's copy of Syft"
                onPress={() => void api.sbomUninstall().then(() => queryClient.invalidateQueries({ queryKey: ["sbom", "tool"] }))}
              />
            )
          ) : isWindows ? (
            <Button icon={Download} isPending={getting} isDisabled={getting} onPress={() => void install()}>
              Get Syft
            </Button>
          ) : (
            <Button icon={ExternalLink} onPress={() => void openUrl(SYFT.docs)}>
              How to Install
            </Button>
          )}
        </li>
      </ul>
    </section>
  );
}

/** Lists an image's packages with Syft as an Activity job: the same job from the Packages tab and Compare. */
export function useListPackages(reference: string, imageId: string) {
  const engine = useActiveKind();
  const { runTask, jobs } = useActivity();
  const title = `List packages in ${reference}`;
  const busy = jobs.some((j) => j.kind === "task" && j.status === "running" && j.title === title);
  useWatching(imageId);
  const generate = () =>
    runTask(engine, title, (id, onOutput) => api.imagePackagesGenerate(engine, reference, imageId, id, onOutput).then(() => undefined), {
      title: `Listed packages in ${reference}`,
      action: { label: "View Packages", href: `/images/${encodeURIComponent(reference)}?tab=packages` },
      invalidate: ["packages"],
      quiet: () => (watching.get(imageId) ?? 0) > 0 && document.visibilityState === "visible",
    });
  return { generate, busy };
}

/** An image's packages: its OS release, then every package grouped by type, filterable, with SBOM export. */
export function ImagePackages({ reference, imageId }: { reference: string; imageId: string }) {
  const engine = useActiveKind();
  const tool = useSbomTool();
  const { install, getting } = useSyftInstall();
  const { notify } = useActivity();
  const report = useQuery({ queryKey: [engine, "packages", imageId], queryFn: () => api.imagePackages(engine, imageId), staleTime: 0 });
  const [query, setQuery] = useState("");
  const [only, setOnly] = useState<string | null>(null);
  const { generate, busy } = useListPackages(reference, imageId);
  const r = report.data;
  const types = useMemo(() => countTypes(r?.packages ?? []), [r]);
  const rows = useMemo(() => packageRows(r?.packages ?? [], query, only), [r, query, only]);
  const isWindows = navigator.userAgent.includes("Windows");

  const exportSbom = async (format: (typeof EXPORTS)[number]) => {
    const path = await save({ title: `Save the SBOM for ${reference}`, defaultPath: `${fileSafe(reference)}.${format.ext}`, filters: [{ name: format.filter, extensions: ["json"] }] });
    if (!path) return;
    try {
      await api.sbomExport(engine, imageId, format.id, path);
      notify({ tone: "ok", title: `Saved the ${format.label} SBOM`, action: { label: "Show in Folder", run: () => void revealItemInDir(path) } }, "success");
    } catch (error) {
      notify({ tone: "danger", title: "Couldn't save the SBOM", description: (error as { message?: string }).message }, "failure");
    }
  };

  if (report.isPending || tool.isPending) return <SkeletonRows rows={4} label="Loading packages" />;
  if (!r) {
    const hasTool = !!tool.data;
    return (
      <EmptyState
        art={<PackageSearch size={36} className="subtle" />}
        title="Packages not listed yet"
        actions={
          hasTool ? (
            <Button variant="primary" icon={PackageSearch} isPending={busy} isDisabled={busy} onPress={generate}>
              List Packages
            </Button>
          ) : isWindows ? (
            <Button variant="primary" icon={Download} isPending={getting} isDisabled={getting} onPress={() => void install()}>
              Get Syft
            </Button>
          ) : (
            <Button icon={ExternalLink} onPress={() => void openUrl(SYFT.docs)}>
              How to Install Syft
            </Button>
          )
        }
      >
        {hasTool
          ? "Syft reads the image on this PC and lists its OS release, OS packages and language packages, and saves an SBOM you can export. Grype scans of this image then read the SBOM instead."
          : "Listing packages uses Syft, Anchore's free, open source SBOM tool. Quayside downloads it into its own folder and checks it against the published checksum."}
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
              <Link className="link" onPress={() => void openUrl(os.homeUrl!)} aria-label={`Open ${os.name ?? os.id}'s website`}>
                Website
              </Link>
            )}
          </span>
        ) : (
          <span className="subtle">No OS release found (a scratch or distroless image)</span>
        )}
        <span className="subtle num">
          {pluralize(r.packages.length, "package")}
          {osCount > 0 && osCount < r.packages.length ? ` · ${osCount} from the OS` : ""}
        </span>
        <span className="toolbar-spacer" />
        <span className="subtle num" title={formatDateTime(r.generatedMs / 1000)}>
          Listed {formatRelative(r.generatedMs / 1000)} with Syft {r.syftVersion ?? ""}
        </span>
        <Button size="sm" icon={RefreshCw} isPending={busy} isDisabled={busy || !tool.data} onPress={generate}>
          List Again
        </Button>
        <ActionMenu
          label="Export SBOM"
          actions={EXPORTS.map((f) => ({ id: f.id, label: f.label, icon: FileDown }))}
          onAction={(id) => void exportSbom(EXPORTS.find((f) => f.id === id)!)}
          trigger={
            <AriaButton className="btn btn-sm" aria-label="Export SBOM">
              <FileDown size={14} aria-hidden="true" />
              <span className="btn-label">Export SBOM</span>
            </AriaButton>
          }
        />
      </div>
      {r.packages.length === 0 ? (
        <EmptyState art={<Package size={36} className="subtle" />} title="No packages found">
          Syft found no OS or language packages in this image. Images built from scratch often have none.
        </EmptyState>
      ) : (
        <>
          <div className="toolbar" role="search">
            <SearchFilter label="Filter packages" value={query} onChange={setQuery} placeholder="Filter packages…" />
            {types.length > 1 && (
              <span className="suggest-row" role="group" aria-label="Show one type">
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
              query={query}
              onClear={() => {
                setQuery("");
                setOnly(null);
              }}
              clearLabel="Clear Filters"
            />
          ) : (
            <PackageList rows={rows} label={`Packages in ${reference}`} layers={r.layers} />
          )}
        </>
      )}
    </div>
  );
}

function FoundIn({ pkg, layers }: { pkg: ImagePackage; layers: number }) {
  if (!pkg.path && !pkg.layer) return <span className="subtle">—</span>;
  return (
    <span className="pkg-found" title={[pkg.path, pkg.layer ? `layer ${pkg.layer} of ${layers}` : null].filter(Boolean).join(", ")}>
      {pkg.path && (
        <span className="mono truncate" translate="no">
          {pkg.path}
        </span>
      )}
      {pkg.layer ? <span className="pkg-layer num">Layer {pkg.layer}</span> : null}
    </span>
  );
}

/** Thousands of rows stay quick: only what's on screen is rendered. */
function PackageList({ rows, label, layers }: { rows: PackageRow[]; label: string; layers: number }) {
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
        <span role="columnheader">Name</span>
        <span role="columnheader">Version</span>
        <span role="columnheader">License</span>
        <span role="columnheader">Found In</span>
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
