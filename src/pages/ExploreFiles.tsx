import { useQuery } from "@tanstack/react-query";
import { Braces, ChevronDown, Download, Fingerprint, GitCompareArrows, Tag } from "lucide-react";
import { lazy, Suspense, useMemo, useState } from "react";
import { Button as AriaButton, Breadcrumb, Breadcrumbs, Link, Tab, TabList, TabPanel, Tabs, type Key } from "react-aria-components";
import { useNavigate, useSearchParams } from "react-router";
import { CopyButton, DetailHeader, MetaItem } from "../components/DetailLayout";
import { LayerBrowser, type LayerSource } from "../components/LayerBrowser";
import { ActionMenu, Button, EmptyState, SkeletonRows } from "../components/ui";
import { api } from "../lib/api";
import { useActivity } from "../lib/activity";
import { compareHref } from "../lib/compare";
import { useActiveKind } from "../lib/engine";
import { formatBytes } from "../lib/format";
import { layerParams } from "../lib/efficiency";
import { useT } from "../lib/i18n";
import { useUi } from "../lib/ui";

const ImageEfficiency = lazy(() => import("../components/Efficiency").then((m) => ({ default: m.ImageEfficiency })));
const CompareDialog = lazy(() => import("../components/CompareDialog").then((m) => ({ default: m.CompareDialog })));

/** `ghcr.io/owner/app:1.0` → repository `ghcr.io/owner/app`, tag `1.0`. */
export function splitReference(reference: string) {
  const at = reference.indexOf("@");
  if (at >= 0) return { repository: reference.slice(0, at), tag: reference.slice(at + 1) };
  const slash = reference.lastIndexOf("/");
  const colon = reference.lastIndexOf(":");
  return colon > slash ? { repository: reference.slice(0, colon), tag: reference.slice(colon + 1) } : { repository: reference, tag: "latest" };
}

// Registry names, as they call themselves.
// i18n-ignore-start
const REGISTRY_LABELS: [string, string][] = [
  ["quay.io/", "Quay"],
  ["mcr.microsoft.com/", "Microsoft"],
  ["ghcr.io/", "GitHub"],
];
// i18n-ignore-end

/** A remote image's layers and files, read from the registry without pulling it. */
export function ExploreFilesPage() {
  const t = useT();
  const [params, setParams] = useSearchParams();
  const reference = params.get("ref") ?? "";
  const platform = params.get("platform");
  const engine = useActiveKind();
  const navigate = useNavigate();
  const { pull } = useActivity();
  const { setActivityOpen } = useUi();
  const [comparing, setComparing] = useState(false);
  const source = useMemo<LayerSource>(() => ({ kind: "remote", reference, platform }), [reference, platform]);
  // The same query the browser runs, so the header shares its result.
  const meta = useQuery({
    queryKey: ["layers", "remote", reference, platform],
    queryFn: () => api.layersRemote(reference, platform),
    enabled: !!reference,
    staleTime: 5 * 60_000,
    retry: false,
  });
  const { repository, tag } = splitReference(reference);
  // i18n-ignore: a registry's name
  const registry = REGISTRY_LABELS.find(([prefix]) => repository.startsWith(prefix))?.[1] ?? "Docker Hub";
  const short = repository.replace(/^(quay\.io|mcr\.microsoft\.com|ghcr\.io|docker\.io)\//, "");
  const info = meta.data;
  const download = info?.layers.reduce((sum, l) => sum + l.size, 0) ?? 0;

  if (!reference) {
    return (
      <div className="page">
        <EmptyState title={t("explore.files.chooseImageLookInside", "Choose an image to look inside")}>{t("explore.files.openRepositoryExploreChoose", "Open a repository in Explore, then choose Browse Files on one of its tags.")}</EmptyState>
      </div>
    );
  }

  return (
    <div className="page page-detail">
      <div className="detail-crumbs">
        <Breadcrumbs className="breadcrumbs">
          <Breadcrumb>
            <Link href="/explore">{t("explore.files.explore", "Explore")}</Link>
          </Breadcrumb>
          <Breadcrumb>
            <Link href={`/explore/repo?name=${encodeURIComponent(repository)}&tab=tags`}>{short}</Link>
          </Breadcrumb>
          <Breadcrumb>
            <Link aria-current="page">{t("explore.files.files", "Files")}</Link>
          </Breadcrumb>
        </Breadcrumbs>
      </div>

      <DetailHeader
        subject={`${short}:${tag}`}
        title={
          <span className="image-title">
            <span>{short}</span>
            <span className="image-tag mono">
              <Tag size={12} aria-hidden="true" />
              {tag}
            </span>
          </span>
        }
        status={
          <>
            <span>{registry}</span>
            {info?.platform && <MetaItem>{info.platform}</MetaItem>}
            {info && <MetaItem>{t("explore.files.layers", { one: "{{count}} layer", other: "{{count}} layers" }, { count: info.layers.length })}</MetaItem>}
            {download > 0 && <MetaItem>{t("explore.files.compressed", "{{size}} compressed", { size: formatBytes(download) })}</MetaItem>}
            {info?.digest && (
              <MetaItem title={info.digest}>
                <Fingerprint size={12} aria-hidden="true" /> <span className="mono">{info.digest.replace("sha256:", "").slice(0, 12)}</span>
                <CopyButton value={info.digest} label={t("explore.files.copyManifestDigest", "Copy manifest digest")} />
              </MetaItem>
            )}
          </>
        }
        actions={
          <>
            {info && info.platforms.length > 1 && (
              <ActionMenu
                label={t("explore.files.platform", "Platform")}
                actions={info.platforms.map((p) => ({ id: p, label: p, hint: p === info.platform ? t("explore.files.showing", "Showing") : undefined }))}
                onAction={(id) => setParams((p) => (p.set("platform", id), p.delete("layer"), p.delete("open"), p), { replace: true })}
                trigger={
                  <AriaButton className="btn" aria-label={t("explore.files.platformAriaLabel", "Platform: {{platform}}", { platform: info.platform ?? t("explore.files.platformDefault", "default") })}>
                    <span className="btn-label mono">{info.platform}</span>
                    <ChevronDown size={14} aria-hidden="true" />
                  </AriaButton>
                }
              />
            )}
            <Button icon={Braces} onPress={() => navigate(`/explore/manifest?ref=${encodeURIComponent(reference)}`)}>
              {t("explore.files.viewManifest", "View Manifest")}
            </Button>
            <Button icon={GitCompareArrows} onPress={() => setComparing(true)}>
              {t("explore.files.compareWith", "Compare With…")}
            </Button>
            <Button variant="primary" icon={Download} onPress={() => (pull(engine, reference), setActivityOpen(true))}>
              {t("explore.files.pull", "Pull")}
            </Button>
          </>
        }
      />

      <Tabs className="tabs" selectedKey={params.get("tab") ?? "layers"} onSelectionChange={(k: Key) => setParams((p) => (p.set("tab", String(k)), p), { replace: true })}>
        <div className="tabs-bar">
          <TabList className="tab-list" aria-label={t("explore.files.imageViews", "Image views")}>
            <Tab id="layers" className="tab">
              {t("explore.files.files", "Files")}
            </Tab>
            <Tab id="efficiency" className="tab">
              {t("explore.files.efficiency", "Efficiency")}
            </Tab>
          </TabList>
        </div>
        <TabPanel id="layers" className="tab-panel">
          <LayerBrowser source={source} />
        </TabPanel>
        <TabPanel id="efficiency" className="tab-panel">
          <Suspense fallback={<SkeletonRows rows={6} label={t("explore.files.loadingEfficiency", "Loading efficiency")} />}>
            <ImageEfficiency source={source} reveal={(target) => setParams((p) => layerParams(p, target))} />
          </Suspense>
        </TabPanel>
      </Tabs>
      {comparing && (
        <Suspense fallback={null}>
          <CompareDialog
            isOpen
            title={t("explore.files.compareAnotherImage", "Compare With Another Image")}
            submitLabel={t("explore.files.compare", "Compare")}
            onClose={() => setComparing(false)}
            onPick={(other) => navigate(compareHref({ kind: "remote", ref: reference, platform }, other))}
          />
        </Suspense>
      )}
    </div>
  );
}
