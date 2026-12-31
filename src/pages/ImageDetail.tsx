import { openUrl } from "@tauri-apps/plugin-opener";
import {
  Boxes,
  CircleArrowUp,
  Code,
  Ellipsis,
  Fingerprint,
  Folder,
  GitCompareArrows,
  Hash,
  HardDrive,
  Plug,
  RefreshCw,
  Scale,
  SquareTerminal,
  Tag,
  Trash,
  TriangleExclamationPoint,
  User,
} from "lucide-react";
import { lazy, Suspense, useMemo, useState } from "react";
import { Button as AriaButton, Breadcrumb, Breadcrumbs, Link, Tab, TabList, TabPanel, Tabs, type Key } from "react-aria-components";
import { ImageSecurity } from "../components/Security";
import { ImageReadiness } from "../components/Readiness";
import { ImagePackages } from "../components/Packages";
import { useNavigate, useParams, useSearchParams } from "react-router";
import { ContainerArt } from "../components/art";
import { EnvSection, LabelsSection } from "../components/ContainerSummary";
import { Collapsible, FocusToggle, useDetailFocus } from "../components/DetailFocus";
import { CopyButton, DetailHeader, Fact, Facts, MetaItem } from "../components/DetailLayout";
import { JsonView } from "../components/Inspect";
import { RunDialog } from "../components/RunDialog";
import { useImageActions } from "../components/ImageActions";
import { pinLabel, pinMenuItem, usePinAction } from "../components/Pins";
import { LayerBrowser, type LayerSource } from "../components/LayerBrowser";
import type { EfficiencySource } from "../components/Efficiency";
import { layerParams } from "../lib/efficiency";
import { containerLamp, IdCode, Lamp } from "../components/status";
import { ActionMenu, Banner, Button, EmptyState, IconButton, PlayIcon, SkeletonRows } from "../components/ui";
import { ButtonGroup } from "../components/pageControls";
import { useQuery } from "@tanstack/react-query";
import { api, type BuildRecord, type Container } from "../lib/api";
import { useAssist } from "../components/ai/useAssist";
import { useActivity } from "../lib/activity";
import { useActiveKind } from "../lib/engine";
import { formatBytes, formatDateTime, formatRelative, shortId } from "../lib/format";
import { summarizeImage } from "../lib/inspect";
import { compareHref, imageReference, matchesImage } from "../lib/compare";
import { hasUpdate, useImageUpdates } from "../lib/imageUpdateResults";
import { checkFor, publishedText } from "../lib/imageUpdateDetails";
import { useContainers, useImages, useRemove } from "../lib/queries";
import { useInspect } from "../lib/detailQueries";
import { useExtensionTabs } from "../lib/quaysideExtensionsHost";
import { ExtensionTabLabel, ExtensionTabPanel, extensionTabName } from "../components/extensions/Tabs";
import { useUi } from "../lib/ui";
import { useT } from "../lib/i18n";

/** The Efficiency tab loads the first time it opens. */
const ImageEfficiency = lazy(() => import("../components/Efficiency").then((m) => ({ default: m.ImageEfficiency })));
/** The Updates tab loads the first time it opens. */
const ImageUpdates = lazy(() => import("../components/ImageUpdates").then((m) => ({ default: m.ImageUpdates })));
/** Compare With… loads its dialog the first time it's chosen. */
const CompareDialog = lazy(() => import("../components/CompareDialog").then((m) => ({ default: m.CompareDialog })));

export { imageReference } from "../lib/compare";

/** The latest successful build Quayside ran that tagged this image, so its Dockerfile can be improved. */
export function builtBy(builds: BuildRecord[] | undefined, reference: string | null): BuildRecord | null {
  if (!builds || !reference) return null;
  const bare = (r: string) => r.replace(/:latest$/, "");
  return builds.find((b) => b.status === "succeeded" && b.spec.tags.some((t) => bare(t) === bare(reference))) ?? null;
}

function isoSeconds(iso: string | null) {
  const ms = iso ? Date.parse(iso) : NaN;
  return Number.isNaN(ms) ? null : ms / 1000;
}

function UsedByPanel({ containers }: { containers: Container[] }) {
  const t = useT();
  if (containers.length === 0) {
    return (
      <EmptyState title={t("imageDetail.usedBy.empty.title", "No containers use this image")}>
        {t("imageDetail.usedBy.empty.body", "Removing it frees its disk space. You can pull it again later.")}
      </EmptyState>
    );
  }
  return (
    <ul className="usedby">
      {containers.map((c) => (
        <li key={c.id}>
          <Link className="usedby-row" href={`/containers/${encodeURIComponent(c.id)}`}>
            <Lamp spec={containerLamp(c)} hideLabel size={12} />
            <span className="usedby-name">{c.name}</span>
            <span className="subtle">{c.status}</span>
          </Link>
        </li>
      ))}
    </ul>
  );
}

export function ImageDetailPage() {
  const t = useT();
  const { ref = "" } = useParams();
  const key = decodeURIComponent(ref);
  const [params, setParams] = useSearchParams();
  const navigate = useNavigate();
  const engine = useActiveKind();
  const images = useImages();
  const containers = useContainers();
  const { pull } = useActivity();
  const { confirm } = useUi();
  const remove = useRemove("image");
  const togglePin = usePinAction();
  const focus = useDetailFocus("readiness");
  const imageActions = useImageActions();
  const [running, setRunning] = useState<string | null>(null);
  const [comparing, setComparing] = useState(false);
  const image = images.data?.find((i) => matchesImage(i, key));
  const updates = useImageUpdates();
  const update = image ? checkFor(updates.data, image) : null;
  const reference = image ? (imageReference(image) ?? image.id) : key;
  const inspect = useInspect("image", image ? reference : undefined);
  const summary = useMemo(() => (inspect.data ? summarizeImage(inspect.data) : null), [inspect.data]);
  const layerSource = useMemo<LayerSource | null>(
    () => (image && summary ? { kind: "local", imageId: image.id, reference, diffIds: summary.layers, sizeBytes: image.sizeBytes ?? summary.sizeBytes ?? null } : null),
    [image?.id, image?.sizeBytes, reference, summary], // eslint-disable-line react-hooks/exhaustive-deps
  );
  const efficiencySource = useMemo<EfficiencySource | null>(
    () => (image ? { kind: "local", imageId: image.id, reference, sizeBytes: image.sizeBytes ?? summary?.sizeBytes ?? null } : null),
    [image?.id, image?.sizeBytes, reference, summary?.sizeBytes], // eslint-disable-line react-hooks/exhaustive-deps
  );
  const tab = params.get("tab") ?? "readiness";
  // Tabs Quayside extensions add to every image's page, while they're on.
  const extensionTabs = useExtensionTabs("image");
  const builds = useQuery({ queryKey: ["builds", engine], queryFn: () => api.builds(engine), staleTime: 30_000 });
  const built = builtBy(builds.data?.filter((b) => b.engine === engine), image ? imageReference(image) : null);
  const optimize = useAssist({
    label: t("imageDetail.optimize", "Optimize Dockerfile"),
    subject: (image && imageReference(image)) ?? key,
    enabled: !!built,
    input: () => ({ assist: "dockerfile", engine, build: built!.id }),
  });

  if (images.isPending) {
    return (
      <div className="page">
        <SkeletonRows rows={3} label={t("imageDetail.loading", "Loading image")} />
      </div>
    );
  }

  if (!image) {
    return (
      <div className="page">
        <EmptyState
          art={<ContainerArt />}
          title={t("imageDetail.missing.title", "This image isn't on this engine")}
          actions={
            <>
              <Button variant="primary" onPress={() => pull(engine, key)}>
                {t("imageDetail.missing.pull", "Pull {{reference}}", { reference: key })}
              </Button>
              <Button onPress={() => navigate("/images")}>{t("imageDetail.missing.back", "Back to Images")}</Button>
            </>
          }
        >
          {t("imageDetail.missing.body", "It may have been removed, or it was never pulled here. Each engine keeps its own images.")}
        </EmptyState>
      </div>
    );
  }

  const tagged = imageReference(image);
  const usedBy = (containers.data ?? []).filter((c) => c.image === tagged || c.image === image.id || shortId(c.image) === shortId(image.id));
  const created = isoSeconds(summary?.createdAt ?? null) ?? image.createdAt;
  // The catalog's scanner reads an `action` prop as code and doesn't extract a t() inside one, so these are translated here.
  const copyIdLabel = t("imageDetail.facts.copyId", "Copy image ID");
  const copyDigestLabel = t("imageDetail.facts.copyDigest", "Copy digest");

  return (
    <div className="page page-detail" data-focus={focus.expanded || undefined}>
      <div className="detail-crumbs">
        <Breadcrumbs className="breadcrumbs">
          <Breadcrumb>
            <Link href="/images">{t("imageDetail.crumbs.images", "Images")}</Link>
          </Breadcrumb>
          <Breadcrumb>
            <Link aria-current="page">{tagged ?? t("imageDetail.crumbs.untagged", "Untagged {{id}}", { id: shortId(image.id) })}</Link>
          </Breadcrumb>
        </Breadcrumbs>
      </div>

      <Collapsible collapsed={focus.expanded}>
        <DetailHeader
          subject={tagged ?? shortId(image.id)}
          title={
            <span className="image-title">
              <span>{image.repository ?? t("imageDetail.untaggedImage", "Untagged image")}</span>
              {image.tag && (
                <span className="image-tag mono">
                  <Tag size={12} aria-hidden="true" />
                  {image.tag}
                </span>
              )}
            </span>
          }
          status={
            <>
              {summary?.platform && <span className="mono">{summary.platform}</span>}
              <MetaItem>{formatBytes(image.sizeBytes ?? summary?.sizeBytes)}</MetaItem>
              {summary && <MetaItem>{t("imageDetail.meta.layers", { one: "{{count}} layer", other: "{{count}} layers" }, { count: summary.layers.length })}</MetaItem>}
              <MetaItem title={formatDateTime(created)}>{t("imageDetail.meta.built", "Built {{when}}", { when: formatRelative(created) })}</MetaItem>
              <MetaItem>
                {t("imageDetail.meta.usedBy", { "=0": "Not used by any container", one: "Used by {{count}} container", other: "Used by {{count}} containers" }, { count: usedBy.length })}
              </MetaItem>
              {image.pin && (
                <MetaItem title={pinLabel(image) ?? undefined}>
                  {t("imageDetail.meta.pin", { app: "Pinned by Quayside", rollback: "Kept for a roll back", other: "Pinned" }, { select: image.pin })}
                </MetaItem>
              )}
              {hasUpdate(update) && (
                <MetaItem title={update?.published ? t("imageDetail.meta.newer", "A newer image was {{published}}", { published: String(publishedText(update.published)) }) : undefined}>
                  <AriaButton
                    className="update-chip stencil"
                    aria-label={t("imageDetail.meta.updateLabel", "Update available, review it")}
                    onPress={() => setParams((p) => (p.set("tab", "updates"), p), { replace: true })}
                  >
                    {t("imageDetail.meta.update", "Update")}
                  </AriaButton>
                </MetaItem>
              )}
              {optimize.button}
            </>
          }
          actions={
            <>
              <IconButton
                icon={Trash}
                label={tagged ? t("imageDetail.remove.label", "Remove {{name}}", { name: tagged }) : t("imageDetail.remove.labelThis", "Remove this image")}
                tooltip={t("imageDetail.remove.tooltip", "Remove image")}
                isDisabled={!!image.pin}
                onPress={async () => {
                  const ok = await confirm({
                    title: tagged ? t("imageDetail.remove.confirmTitle", "Remove {{name}}?", { name: tagged }) : t("imageDetail.remove.confirmTitleThis", "Remove this image?"),
                    body: usedBy.length
                      ? t(
                          "imageDetail.remove.confirmBodyInUse",
                          { one: "{{count}} container still uses it, so the engine will refuse until it's removed.", other: "{{count}} containers still use it, so the engine will refuse until they're removed." },
                          { count: usedBy.length },
                        )
                      : t("imageDetail.remove.confirmBody", "Its layers are deleted unless another image shares them. You can pull it again later."),
                    confirmLabel: t("imageDetail.remove.confirmLabel", "Remove Image"),
                  });
                  if (ok) remove.mutate({ id: reference, name: tagged ?? shortId(image.id) }, { onSuccess: () => navigate("/images") });
                }}
              />
              <ButtonGroup label={t("imageDetail.actions.label", "Image actions")}>
                {tagged && (
                  <Button icon={RefreshCw} onPress={() => pull(engine, tagged)}>
                    {t("imageDetail.actions.pullAgain", "Pull Again")}
                  </Button>
                )}
                <ActionMenu
                  label={t("imageDetail.actions.more", "More image actions")}
                  actions={[...imageActions.menuFor(tagged), { id: "compare", label: t("imageDetail.actions.compare", "Compare With…"), icon: GitCompareArrows, separatorBefore: true }, pinMenuItem(image)]}
                  onAction={(id) => (id === "compare" ? setComparing(true) : id === "pin" ? void togglePin(image) : imageActions.handle(id, tagged))}
                  onOpen={imageActions.menuOpened}
                  trigger={
                    <AriaButton className="btn" aria-label={t("imageDetail.actions.more", "More image actions")}>
                      <Ellipsis size={16} aria-hidden="true" />
                      <span className="btn-label">{t("imageDetail.actions.moreButton", "More")}</span>
                    </AriaButton>
                  }
                />
              </ButtonGroup>
              <Button variant="primary" icon={PlayIcon} onPress={() => setRunning(reference)}>
                {t("imageDetail.actions.run", "Run…")}
              </Button>
            </>
          }
        />
        {optimize.panel}
        {summary?.description && <p className="image-description">{summary.description}</p>}

        <Facts fold label={tagged ? t("imageDetail.facts.label", "About {{name}}", { name: tagged }) : t("imageDetail.facts.labelThis", "About this image")}>
          <Fact icon={SquareTerminal} label={t("imageDetail.facts.runs", "Runs")} wide={((summary?.entrypoint ?? "") + (summary?.command ?? "")).length > 28}>
            {summary ? (
              summary.entrypoint || summary.command ? (
                <code className="mono clamp-2" translate="no" title={[summary.entrypoint, summary.command].filter(Boolean).join(" ")}>
                  {[summary.entrypoint, summary.command].filter(Boolean).join(" ")}
                </code>
              ) : (
                <span className="subtle">{t("imageDetail.facts.noCommand", "No default command")}</span>
              )
            ) : (
              <span className="skeleton" style={{ width: "10rem" }} />
            )}
          </Fact>
          <Fact icon={Plug} label={t("imageDetail.facts.ports", "Exposed ports")}>
            {summary?.exposedPorts.length ? (
              <span className="endpoints">
                {summary.exposedPorts.map((p) => (
                  <span key={p} className="endpoint" data-state="unpublished">
                    <span className="endpoint-host mono">{p}</span>
                  </span>
                ))}
              </span>
            ) : (
              <span className="subtle">{t("imageDetail.facts.noPorts", "None declared")}</span>
            )}
          </Fact>
          <Fact icon={Hash} label={t("imageDetail.facts.id", "Image ID")} action={<CopyButton value={image.id} label={copyIdLabel} />}>
            <IdCode id={image.id} />
          </Fact>
          {summary?.digest && (
            <Fact icon={Fingerprint} label={t("imageDetail.facts.digest", "Digest")} wide action={<CopyButton value={summary.digest} label={copyDigestLabel} />}>
              <span className="mono truncate" title={summary.digest} translate="no" style={{ display: "block" }}>
                {summary.digest}
              </span>
            </Fact>
          )}
          {summary?.workingDir && summary.workingDir !== "/" && (
            <Fact icon={Folder} label={t("imageDetail.facts.workingDir", "Working directory")}>
              <code className="mono">{summary.workingDir}</code>
            </Fact>
          )}
          {summary?.user && (
            <Fact icon={User} label={t("imageDetail.facts.user", "User")}>
              <code className="mono">{summary.user}</code>
            </Fact>
          )}
          {summary?.volumes.length ? (
            <Fact icon={HardDrive} label={t("imageDetail.facts.volumes", "Volumes")}>
              <code className="mono">{summary.volumes.join(", ")}</code>
            </Fact>
          ) : null}
          {summary?.baseImage && (
            <Fact icon={Boxes} label={t("imageDetail.facts.baseImage", "Based on")} wide={summary.baseImage.length > 28}>
              <span className="mono truncate fact-line" translate="no" title={summary.baseImage}>
                {summary.baseImage}
              </span>
            </Fact>
          )}
          {summary?.version && (
            <Fact icon={Tag} label={t("imageDetail.facts.version", "Version")}>
              {summary.version}
            </Fact>
          )}
          {summary?.source && (
            <Fact icon={Code} label={t("imageDetail.facts.source", "Source")} wide={summary.source.length > 36}>
              <Link className="link truncate fact-line" onPress={() => void openUrl(summary.source!)} aria-label={t("imageDetail.facts.openSource", "Open source at {{url}}", { url: summary.source })}>
                {summary.source.replace(/^https?:\/\/(www\.)?/, "")}
              </Link>
            </Fact>
          )}
          {summary?.license && (
            <Fact icon={Scale} label={t("imageDetail.facts.license", "License")}>
              {/^https?:\/\//.test(summary.license) ? (
                <Link className="link" onPress={() => void openUrl(summary.license!)}>
                  {t("imageDetail.facts.viewLicense", "View license")}
                </Link>
              ) : (
                summary.license
              )}
            </Fact>
          )}
        </Facts>
      </Collapsible>

      <Tabs className="tabs" selectedKey={tab} onSelectionChange={(k: Key) => setParams((p) => (p.set("tab", String(k)), p), { replace: true })}>
        <div className="tabs-bar">
          <TabList className="tab-list" aria-label={t("imageDetail.tabs.label", "Image views")}>
            <Tab id="readiness" className="tab">
              {t("imageDetail.tabs.readiness", "Readiness")}
            </Tab>
            <Tab id="layers" className="tab">
              {t("imageDetail.tabs.layers", "Layers")}
            </Tab>
            <Tab id="efficiency" className="tab">
              {t("imageDetail.tabs.efficiency", "Efficiency")}
            </Tab>
            <Tab id="config" className="tab">
              {t("imageDetail.tabs.config", "Config")}
            </Tab>
            <Tab id="packages" className="tab">
              {t("imageDetail.tabs.packages", "Packages")}
            </Tab>
            <Tab id="containers" className="tab">
              {usedBy.length ? t("imageDetail.tabs.containersCount", "Containers ({{count}})", { count: usedBy.length }) : t("imageDetail.tabs.containers", "Containers")}
            </Tab>
            <Tab id="security" className="tab">
              {t("imageDetail.tabs.security", "Security")}
            </Tab>
            {tagged && (
              <Tab id="updates" className="tab">
                {t("imageDetail.tabs.updates", "Updates")}
                {hasUpdate(update) && (
                  <>
                    <CircleArrowUp size={12} className="tab-update" aria-hidden="true" />
                    <span className="visually-hidden">{t("imageDetail.tabs.updateAvailable", ", update available")}</span>
                  </>
                )}
              </Tab>
            )}
            <Tab id="inspect" className="tab">
              {t("imageDetail.tabs.inspect", "Inspect")}
            </Tab>
            {extensionTabs.map((entry) => (
              <Tab key={entry.key} id={entry.key} className="tab" aria-label={extensionTabName(entry)}>
                <ExtensionTabLabel entry={entry} />
              </Tab>
            ))}
          </TabList>
          <FocusToggle expanded={focus.expanded} onToggle={focus.toggle} />
        </div>
        <TabPanel id="readiness" className="tab-panel">
          <ImageReadiness reference={reference} imageId={image.id} openTab={(t) => setParams((p) => (p.set("tab", t), p))} />
        </TabPanel>
        <TabPanel id="layers" className="tab-panel">
          {summary ? <LayerBrowser source={layerSource!} /> : <SkeletonRows rows={6} label={t("imageDetail.layers.loading", "Loading layers")} />}
        </TabPanel>
        <TabPanel id="efficiency" className="tab-panel">
          <Suspense fallback={<SkeletonRows rows={6} label={t("imageDetail.efficiency.loading", "Loading efficiency")} />}>
            <ImageEfficiency source={efficiencySource!} reveal={(target) => setParams((p) => layerParams(p, target))} />
          </Suspense>
        </TabPanel>
        <TabPanel id="config" className="tab-panel">
          {summary ? (
            <div className="summary">
              <EnvSection env={summary.env} />
              <LabelsSection labels={summary.labels} />
            </div>
          ) : (
            <SkeletonRows rows={6} label={t("imageDetail.config.loading", "Loading configuration")} />
          )}
        </TabPanel>
        <TabPanel id="packages" className="tab-panel">
          <ImagePackages reference={reference} imageId={image.id} />
        </TabPanel>
        <TabPanel id="containers" className="tab-panel">
          <UsedByPanel containers={usedBy} />
        </TabPanel>
        <TabPanel id="security" className="tab-panel">
          <ImageSecurity reference={reference} imageId={image.id} />
        </TabPanel>
        {tagged && (
          <TabPanel id="updates" className="tab-panel">
            <Suspense fallback={<SkeletonRows rows={4} label={t("imageDetail.updates.loading", "Loading updates")} />}>
              <ImageUpdates image={image} reference={tagged} usedBy={usedBy} />
            </Suspense>
          </TabPanel>
        )}
        <TabPanel id="inspect" className="tab-panel">
          {inspect.error ? (
            <Banner tone="danger" icon={TriangleExclamationPoint} title={t("imageDetail.inspect.error", "Couldn't load details")}>
              {inspect.error.message}
            </Banner>
          ) : inspect.data ? (
            <JsonView value={inspect.data} label={t("imageDetail.inspect.label", "Details for {{name}} as JSON", { name: reference })} />
          ) : (
            <SkeletonRows rows={8} label={t("imageDetail.inspect.loading", "Loading details")} />
          )}
        </TabPanel>
        {extensionTabs.map((entry) => (
          <TabPanel key={entry.key} id={entry.key} className="tab-panel">
            <ExtensionTabPanel entry={entry} context={{ kind: "tab", tab: entry.tab.id, target: "image", ref: reference }} />
          </TabPanel>
        ))}
      </Tabs>
      <RunDialog image={running} onClose={() => setRunning(null)} />
      {comparing && (
        <Suspense fallback={null}>
          <CompareDialog
            isOpen
            title={t("imageDetail.compare.title", "Compare With Another Image")}
            submitLabel={t("imageDetail.compare.submit", "Compare")}
            excludeId={image.id}
            onClose={() => setComparing(false)}
            onPick={(other) => navigate(compareHref({ kind: "local", ref: tagged ?? image.id }, other))}
          />
        </Suspense>
      )}
      {imageActions.dialogs}
    </div>
  );
}
