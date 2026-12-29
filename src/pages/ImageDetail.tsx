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
import { ActionMenu, Banner, Button, ButtonGroup, EmptyState, IconButton, PlayIcon, SkeletonRows } from "../components/ui";
import { useQuery } from "@tanstack/react-query";
import { api, type BuildRecord, type Container } from "../lib/api";
import { useAssist } from "../components/ai/Assist";
import { useActivity } from "../lib/activity";
import { useActiveKind } from "../lib/engine";
import { formatBytes, formatDateTime, formatRelative, pluralize, shortId } from "../lib/format";
import { summarizeImage } from "../lib/inspect";
import { compareHref, imageReference, matchesImage } from "../lib/compare";
import { checkFor, hasUpdate, publishedText, useImageUpdates } from "../lib/imageUpdateResults";
import { useContainers, useImages, useInspect, useRemove } from "../lib/queries";
import { useExtensionTabs } from "../lib/quaysideExtensions";
import { ExtensionTabLabel, ExtensionTabPanel, extensionTabName } from "../components/extensions/Tabs";
import { useUi } from "../lib/ui";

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
  if (containers.length === 0) {
    return (
      <EmptyState title="No containers use this image">Removing it frees its disk space. You can pull it again later.</EmptyState>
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
  const focus = useDetailFocus();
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
  const optimize = useAssist({ label: "Optimize Dockerfile", subject: (image && imageReference(image)) ?? key, enabled: !!built, input: () => ({ assist: "dockerfile", engine, build: built!.id }) });

  if (images.isPending) {
    return (
      <div className="page">
        <SkeletonRows rows={3} label="Loading image" />
      </div>
    );
  }

  if (!image) {
    return (
      <div className="page">
        <EmptyState
          art={<ContainerArt />}
          title="This image isn't on this engine"
          actions={
            <>
              <Button variant="primary" onPress={() => pull(engine, key)}>
                Pull {key}
              </Button>
              <Button onPress={() => navigate("/images")}>Back to Images</Button>
            </>
          }
        >
          It may have been removed, or it was never pulled here. Each engine keeps its own images.
        </EmptyState>
      </div>
    );
  }

  const tagged = imageReference(image);
  const usedBy = (containers.data ?? []).filter((c) => c.image === tagged || c.image === image.id || shortId(c.image) === shortId(image.id));
  const created = isoSeconds(summary?.createdAt ?? null) ?? image.createdAt;

  return (
    <div className="page page-detail" data-focus={focus.expanded || undefined}>
      <div className="detail-crumbs">
        <Breadcrumbs className="breadcrumbs">
          <Breadcrumb>
            <Link href="/images">Images</Link>
          </Breadcrumb>
          <Breadcrumb>
            <Link aria-current="page">{tagged ?? `Untagged ${shortId(image.id)}`}</Link>
          </Breadcrumb>
        </Breadcrumbs>
      </div>

      <Collapsible collapsed={focus.expanded}>
        <DetailHeader
          title={
            <span className="image-title">
              <span>{image.repository ?? "Untagged image"}</span>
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
              {summary && <MetaItem>{pluralize(summary.layers.length, "layer")}</MetaItem>}
              <MetaItem title={formatDateTime(created)}>Built {formatRelative(created)}</MetaItem>
              <MetaItem>{usedBy.length ? `Used by ${pluralize(usedBy.length, "container")}` : "Not used by any container"}</MetaItem>
              {image.pin && <MetaItem title={pinLabel(image) ?? undefined}>{image.pin === "app" ? "Pinned by Quayside" : image.pin === "rollback" ? "Kept for a roll back" : "Pinned"}</MetaItem>}
              {hasUpdate(update) && (
                <MetaItem title={update?.published ? `A newer image was ${publishedText(update.published)}` : undefined}>
                  <AriaButton className="update-chip stencil" aria-label="Update available, review it" onPress={() => setParams((p) => (p.set("tab", "updates"), p), { replace: true })}>
                    Update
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
                label={`Remove ${tagged ?? "this image"}`}
                tooltip="Remove image"
                isDisabled={!!image.pin}
                onPress={async () => {
                  const ok = await confirm({
                    title: `Remove ${tagged ?? "this image"}?`,
                    body: usedBy.length
                      ? `${pluralize(usedBy.length, "container")} still use it, so the engine will refuse until they're removed.`
                      : "Its layers are deleted unless another image shares them. You can pull it again later.",
                    confirmLabel: "Remove Image",
                  });
                  if (ok) remove.mutate({ id: reference, name: tagged ?? shortId(image.id) }, { onSuccess: () => navigate("/images") });
                }}
              />
              <ButtonGroup label="Image actions">
                {tagged && (
                  <Button icon={RefreshCw} onPress={() => pull(engine, tagged)}>
                    Pull Again
                  </Button>
                )}
                <ActionMenu
                  label="More image actions"
                  actions={[...imageActions.menuFor(tagged), { id: "compare", label: "Compare With…", icon: GitCompareArrows, separatorBefore: true }, pinMenuItem(image)]}
                  onAction={(id) => (id === "compare" ? setComparing(true) : id === "pin" ? void togglePin(image) : imageActions.handle(id, tagged))}
                  trigger={
                    <AriaButton className="btn" aria-label="More image actions">
                      <Ellipsis size={16} aria-hidden="true" />
                      <span className="btn-label">More</span>
                    </AriaButton>
                  }
                />
              </ButtonGroup>
              <Button variant="primary" icon={PlayIcon} onPress={() => setRunning(reference)}>
                Run…
              </Button>
            </>
          }
        />
        {optimize.panel}
        {summary?.description && <p className="image-description">{summary.description}</p>}

        <Facts label={`About ${tagged ?? "this image"}`}>
          <Fact icon={SquareTerminal} label="Runs" wide={((summary?.entrypoint ?? "") + (summary?.command ?? "")).length > 28}>
            {summary ? (
              summary.entrypoint || summary.command ? (
                <code className="mono clamp-2" translate="no" title={[summary.entrypoint, summary.command].filter(Boolean).join(" ")}>
                  {[summary.entrypoint, summary.command].filter(Boolean).join(" ")}
                </code>
              ) : (
                <span className="subtle">No default command</span>
              )
            ) : (
              <span className="skeleton" style={{ width: "10rem" }} />
            )}
          </Fact>
          <Fact icon={Plug} label="Exposed ports">
            {summary?.exposedPorts.length ? (
              <span className="endpoints">
                {summary.exposedPorts.map((p) => (
                  <span key={p} className="endpoint" data-state="unpublished">
                    <span className="endpoint-host mono">{p}</span>
                  </span>
                ))}
              </span>
            ) : (
              <span className="subtle">None declared</span>
            )}
          </Fact>
          <Fact icon={Hash} label="Image ID" action={<CopyButton value={image.id} label="Copy image ID" />}>
            <IdCode id={image.id} />
          </Fact>
          {summary?.digest && (
            <Fact icon={Fingerprint} label="Digest" wide action={<CopyButton value={summary.digest} label="Copy digest" />}>
              <span className="mono truncate" title={summary.digest} translate="no" style={{ display: "block" }}>
                {summary.digest}
              </span>
            </Fact>
          )}
          {summary?.workingDir && summary.workingDir !== "/" && (
            <Fact icon={Folder} label="Working directory">
              <code className="mono">{summary.workingDir}</code>
            </Fact>
          )}
          {summary?.user && (
            <Fact icon={User} label="User">
              <code className="mono">{summary.user}</code>
            </Fact>
          )}
          {summary?.volumes.length ? (
            <Fact icon={HardDrive} label="Volumes">
              <code className="mono">{summary.volumes.join(", ")}</code>
            </Fact>
          ) : null}
          {summary?.baseImage && (
            <Fact icon={Boxes} label="Based on" wide={summary.baseImage.length > 28}>
              <span className="mono truncate fact-line" translate="no" title={summary.baseImage}>
                {summary.baseImage}
              </span>
            </Fact>
          )}
          {summary?.version && (
            <Fact icon={Tag} label="Version">
              {summary.version}
            </Fact>
          )}
          {summary?.source && (
            <Fact icon={Code} label="Source" wide={summary.source.length > 36}>
              <Link className="link truncate fact-line" onPress={() => void openUrl(summary.source!)} aria-label={`Open source at ${summary.source}`}>
                {summary.source.replace(/^https?:\/\/(www\.)?/, "")}
              </Link>
            </Fact>
          )}
          {summary?.license && (
            <Fact icon={Scale} label="License">
              {/^https?:\/\//.test(summary.license) ? (
                <Link className="link" onPress={() => void openUrl(summary.license!)}>
                  View license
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
          <TabList className="tab-list" aria-label="Image views">
            <Tab id="readiness" className="tab">
              Readiness
            </Tab>
            <Tab id="layers" className="tab">
              Layers
            </Tab>
            <Tab id="efficiency" className="tab">
              Efficiency
            </Tab>
            <Tab id="config" className="tab">
              Config
            </Tab>
            <Tab id="packages" className="tab">
              Packages
            </Tab>
            <Tab id="containers" className="tab">
              Containers{usedBy.length ? ` (${usedBy.length})` : ""}
            </Tab>
            <Tab id="security" className="tab">
              Security
            </Tab>
            {tagged && (
              <Tab id="updates" className="tab">
                Updates
                {hasUpdate(update) && (
                  <>
                    <CircleArrowUp size={12} className="tab-update" aria-hidden="true" />
                    <span className="visually-hidden">, update available</span>
                  </>
                )}
              </Tab>
            )}
            <Tab id="inspect" className="tab">
              Inspect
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
          {summary ? <LayerBrowser source={layerSource!} /> : <SkeletonRows rows={6} label="Loading layers" />}
        </TabPanel>
        <TabPanel id="efficiency" className="tab-panel">
          <Suspense fallback={<SkeletonRows rows={6} label="Loading efficiency" />}>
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
            <SkeletonRows rows={6} label="Loading configuration" />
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
            <Suspense fallback={<SkeletonRows rows={4} label="Loading updates" />}>
              <ImageUpdates image={image} reference={tagged} usedBy={usedBy} />
            </Suspense>
          </TabPanel>
        )}
        <TabPanel id="inspect" className="tab-panel">
          {inspect.error ? (
            <Banner tone="danger" icon={TriangleExclamationPoint} title="Couldn't load details">
              {inspect.error.message}
            </Banner>
          ) : inspect.data ? (
            <JsonView value={inspect.data} label={`Details for ${reference} as JSON`} />
          ) : (
            <SkeletonRows rows={8} label="Loading details" />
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
            title="Compare With Another Image"
            submitLabel="Compare"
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
