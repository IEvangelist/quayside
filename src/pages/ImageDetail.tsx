import { useQuery } from "@tanstack/react-query";
import { openUrl } from "@tauri-apps/plugin-opener";
import {
  Boxes,
  Code,
  Ellipsis,
  Fingerprint,
  Folder,
  Hash,
  HardDrive,
  Layers,
  Plug,
  RefreshCw,
  Scale,
  SquareTerminal,
  Tag,
  Trash,
  TriangleExclamationPoint,
  User,
} from "lucide-react";
import { useMemo, useState } from "react";
import { Button as AriaButton, Breadcrumb, Breadcrumbs, Link, Tab, TabList, TabPanel, Tabs, type Key } from "react-aria-components";
import { ImageSecurity } from "../components/Security";
import { useNavigate, useParams, useSearchParams } from "react-router";
import { ContainerArt } from "../components/art";
import { EnvSection, LabelsSection } from "../components/ContainerSummary";
import { Collapsible, FocusToggle, useDetailFocus } from "../components/DetailFocus";
import { CopyButton, DetailHeader, Fact, Facts, MetaItem } from "../components/DetailLayout";
import { JsonView } from "../components/Inspect";
import { RunDialog } from "../components/RunDialog";
import { useImageActions } from "../components/ImageActions";
import { containerLamp, IdCode, Lamp } from "../components/status";
import { ActionMenu, Banner, Button, ButtonGroup, EmptyState, IconButton, PlayIcon, SkeletonRows } from "../components/ui";
import { api, supportOf, type Container, type Image } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useActiveKind, useEngine } from "../lib/engine";
import { formatBytes, formatDateTime, formatRelative, pluralize, shortId } from "../lib/format";
import { summarizeImage, type ImageSummary } from "../lib/inspect";
import { useContainers, useImages, useInspect, useRemove } from "../lib/queries";
import { useUi } from "../lib/ui";

export const imageReference = (i: Image) => (i.repository ? `${i.repository}${i.tag ? `:${i.tag}` : ""}` : null);

function matchesImage(i: Image, key: string) {
  return imageReference(i) === key || i.id === key || shortId(i.id) === shortId(key) || (i.repository === key && i.tag === "latest");
}

function isoSeconds(iso: string | null) {
  const ms = iso ? Date.parse(iso) : NaN;
  return Number.isNaN(ms) ? null : ms / 1000;
}

function LayersPanel({ reference, summary }: { reference: string; summary: ImageSummary }) {
  const engine = useActiveKind();
  const { activeInfo } = useEngine();
  const support = supportOf(activeInfo, "images.history");
  const supported = support?.support !== "unsupported";
  const history = useQuery({ queryKey: [engine, "images", "history", reference], queryFn: () => api.imageHistory(engine, reference), enabled: supported });

  if (!supported || history.error) {
    return (
      <div className="layers-panel">
        <p className="summary-empty">
          {supported ? `Build steps aren't available: ${history.error?.message}` : "This engine doesn't report build steps, so these are the image's layers by content digest, base first."}
        </p>
        <ol className="layer-list">
          {summary.layers.map((digest, i) => (
            <li key={digest} className="layer-row">
              <span className="layer-index num">{i + 1}</span>
              <Layers size={14} className="subtle" aria-hidden="true" />
              <span className="mono truncate" title={digest} translate="no">
                {digest}
              </span>
              <CopyButton value={digest} label={`Copy layer ${i + 1} digest`} />
            </li>
          ))}
        </ol>
      </div>
    );
  }
  if (history.isPending) return <SkeletonRows rows={6} label="Loading build steps" />;
  const steps = [...history.data].reverse();
  const largest = Math.max(1, ...steps.map((s) => s.sizeBytes ?? 0));
  return (
    <div className="layers-panel">
      <ol className="layer-list">
        {steps.map((step, i) => {
          const size = step.sizeBytes ?? 0;
          return (
            <li key={i} className="layer-row" data-empty={size === 0 || undefined}>
              <span className="layer-index num">{i + 1}</span>
              <code className="mono layer-step" title={step.createdBy} translate="no">
                {step.createdBy || "(no instruction recorded)"}
              </code>
              <span className="layer-size num">
                <span className="layer-bar" style={{ inlineSize: `${Math.max(size ? 4 : 0, (size / largest) * 100)}%` }} aria-hidden="true" />
                {size ? formatBytes(size) : "metadata"}
              </span>
            </li>
          );
        })}
      </ol>
    </div>
  );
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
  const focus = useDetailFocus();
  const imageActions = useImageActions();
  const [running, setRunning] = useState<string | null>(null);
  const image = images.data?.find((i) => matchesImage(i, key));
  const reference = image ? (imageReference(image) ?? image.id) : key;
  const inspect = useInspect("image", image ? reference : undefined);
  const summary = useMemo(() => (inspect.data ? summarizeImage(inspect.data) : null), [inspect.data]);
  const tab = params.get("tab") ?? "layers";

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
            </>
          }
          actions={
            <>
              <IconButton
                icon={Trash}
                label={`Remove ${tagged ?? "this image"}`}
                tooltip="Remove image"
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
                  actions={imageActions.menuFor(tagged)}
                  onAction={(id) => imageActions.handle(id, tagged)}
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
            <Tab id="layers" className="tab">
              Layers
            </Tab>
            <Tab id="config" className="tab">
              Config
            </Tab>
            <Tab id="containers" className="tab">
              Containers{usedBy.length ? ` (${usedBy.length})` : ""}
            </Tab>
            <Tab id="security" className="tab">
              Security
            </Tab>
            <Tab id="inspect" className="tab">
              Inspect
            </Tab>
          </TabList>
          <FocusToggle expanded={focus.expanded} onToggle={focus.toggle} />
        </div>
        <TabPanel id="layers" className="tab-panel">
          {summary ? <LayersPanel reference={reference} summary={summary} /> : <SkeletonRows rows={6} label="Loading layers" />}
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
        <TabPanel id="containers" className="tab-panel">
          <UsedByPanel containers={usedBy} />
        </TabPanel>
        <TabPanel id="security" className="tab-panel">
          <ImageSecurity reference={reference} imageId={image.id} />
        </TabPanel>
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
      </Tabs>
      <RunDialog image={running} onClose={() => setRunning(null)} />
      {imageActions.dialogs}
    </div>
  );
}
