import { useQuery } from "@tanstack/react-query";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { ArrowUpRight, Folder, FolderOpen, HardDrive, MemoryStick, Package, RotateCw, TriangleExclamationPoint, type LucideIcon } from "lucide-react";
import { useState } from "react";
import { Link } from "react-aria-components";
import { useNavigate } from "react-router";
import { api, type MountScope, type MountSource, type MountUser } from "../lib/api";
import { useActiveKind } from "../lib/engine";
import { formatBytes, pluralize } from "../lib/format";
import { CopyButton } from "./DetailLayout";
import { Section } from "./Section";
import { Banner, Button, IconButton, SkeletonRows } from "./ui";

const KIND: Record<MountSource["kind"], { label: string; icon: LucideIcon }> = {
  bind: { label: "Folder", icon: Folder },
  volume: { label: "Volume", icon: HardDrive },
  anonymous: { label: "Anonymous volume", icon: Package },
  tmpfs: { label: "In memory", icon: MemoryStick },
};

function sourceName(s: MountSource) {
  if (s.kind === "tmpfs") return "tmpfs";
  if (s.kind === "anonymous") return s.source ? s.source.slice(0, 12) : "Created with the container";
  return s.source ?? "—";
}

/** True for a path on this PC that Explorer can open. */
const onThisPc = (s: MountSource) => s.kind === "bind" && !!s.host && !!s.source;

/** Named volume sizes are counted on request, since that means reading every file in them. */
function VolumeSize({ name }: { name: string }) {
  const engine = useActiveKind();
  const [asked, setAsked] = useState(false);
  const size = useQuery({ queryKey: [engine, "volume-size", name], queryFn: () => api.volumeSize(engine, name), enabled: asked, staleTime: 60_000, retry: false });
  if (size.data != null) return <span className="mount-size num">{formatBytes(size.data)}</span>;
  if (size.error)
    return (
      <span className="tag" data-tone="warn" title={size.error.message}>
        Size unknown
      </span>
    );
  return (
    <Button size="sm" variant="quiet" isPending={size.isFetching} onPress={() => setAsked(true)}>
      Measure
    </Button>
  );
}

function Mode({ u }: { u: MountUser }) {
  return u.readOnly ? (
    <span className="tag" data-tone="warn">
      Read-only
    </span>
  ) : null;
}

function SourceRow({ s, app }: { s: MountSource; app: boolean }) {
  const navigate = useNavigate();
  const here = s.users.filter((u) => u.inScope);
  const elsewhere = s.users.filter((u) => !u.inScope);
  const { label, icon: Icon } = KIND[s.kind];
  const name = sourceName(s);
  const missing = s.kind === "bind" && s.host && !s.host.exists;
  const empty = s.kind === "bind" && s.host?.exists && s.host.isDir && s.host.empty;
  return (
    <tr>
      <th scope="row">
        <span className="mount-source">
          <span className="mount-path">
            <Icon size={14} aria-hidden="true" className="subtle" />
            <span className="kv-key mono" title={s.source ?? undefined} translate="no">
              {name}
            </span>
          </span>
          <span className="tag">{label}</span>
          {missing && (
            <span className="tag" data-tone="warn" title="Nothing is at this path on this PC. Engines usually create an empty folder in its place.">
              Missing
            </span>
          )}
          {empty && (
            <span className="tag" data-tone="warn" title="The folder exists but has nothing in it.">
              Empty
            </span>
          )}
          {s.kind === "bind" && !s.host && (
            <span className="tag" title="This path is inside the engine's Linux VM, not a folder on this PC.">
              In the engine
            </span>
          )}
          {s.kind === "volume" && s.source && <VolumeSize name={s.source} />}
        </span>
      </th>
      <td>
        <ul className="mount-users">
          {here.map((u) => (
            <li key={`${u.containerId ?? u.service}-${u.target}`}>
              {app && (
                <>
                  <span className="mono" translate="no">
                    {u.service ?? u.container}
                  </span>
                  <span className="subtle" aria-hidden="true">
                    →
                  </span>
                  <span className="visually-hidden"> at </span>
                </>
              )}
              <code className="mono" translate="no">
                {u.target}
              </code>
              <Mode u={u} />
              {!u.containerId && <span className="muted">Not created yet</span>}
            </li>
          ))}
        </ul>
      </td>
      <td>
        {elsewhere.length === 0 ? (
          <span className="muted">{s.kind === "tmpfs" || s.kind === "anonymous" ? "Only this container" : "No one else"}</span>
        ) : (
          <ul className="mount-users">
            {elsewhere.map((u) => (
              <li key={`${u.containerId ?? u.service}-${u.target}`}>
                {u.containerId ? (
                  <Link className="link mono" href={`/containers/${encodeURIComponent(u.containerId)}`} translate="no">
                    {u.container}
                  </Link>
                ) : (
                  <span className="mono" translate="no">
                    {u.project ? `${u.project}/` : ""}
                    {u.service}
                  </span>
                )}
                <span className="subtle" aria-hidden="true">
                  →
                </span>
                <span className="visually-hidden"> at </span>
                <code className="mono" translate="no">
                  {u.target}
                </code>
                <Mode u={u} />
                {u.containerId && !u.running && <span className="muted">Stopped</span>}
              </li>
            ))}
          </ul>
        )}
      </td>
      <td className="kv-action">
        <span className="mount-actions">
          {onThisPc(s) && !missing && <IconButton size="sm" icon={FolderOpen} label={`Show ${name} in Explorer`} tooltip="Show in Explorer" onPress={() => void revealItemInDir(s.source!)} />}
          {s.kind === "volume" && s.source && (
            <IconButton size="sm" icon={ArrowUpRight} label={`Open volume ${name}`} tooltip="Open volume" onPress={() => navigate(`/volumes/${encodeURIComponent(s.source!)}`)} />
          )}
          {s.source && s.kind !== "anonymous" && <CopyButton value={s.source} label={s.kind === "bind" ? "Copy path" : "Copy volume name"} />}
        </span>
      </td>
    </tr>
  );
}

/**
 * Where a container's or an app's data lives: each source (a folder on this PC, a named or
 * anonymous volume, or memory) with the paths it's mounted at, and who else mounts it.
 */
export function MountsPanel({ scope, label }: { scope: MountScope; label: string }) {
  const engine = useActiveKind();
  const query = useQuery({ queryKey: [engine, "mounts", scope], queryFn: () => api.mounts(engine, scope), staleTime: 5_000 });
  const app = scope.kind === "app";
  if (query.error)
    return (
      <Banner
        tone="danger"
        icon={TriangleExclamationPoint}
        title="Couldn't read the mounts"
        actions={
          <Button size="sm" onPress={() => void query.refetch()}>
            Try Again
          </Button>
        }
      >
        {query.error.message}
      </Banner>
    );
  if (!query.data) return <SkeletonRows rows={3} label="Loading mounts" />;
  const sources = query.data.sources;
  const shared = sources.filter((s) => s.users.some((u) => !u.inScope)).length;
  const flagged = sources.filter((s) => s.kind === "bind" && s.host && (!s.host.exists || (s.host.isDir && s.host.empty))).length;
  const facts = [pluralize(sources.length, "source"), shared > 0 && `${shared} shared with ${app ? "containers outside the app" : "other containers"}`, flagged > 0 && `${pluralize(flagged, "folder")} missing or empty`].filter(Boolean);
  return (
    <div className="summary">
      <Section
        id="mounts"
        title="Mounts"
        count={sources.length || undefined}
        actions={
          <Button size="sm" variant="quiet" icon={RotateCw} isPending={query.isRefetching} onPress={() => void query.refetch()}>
            Refresh
          </Button>
        }
      >
        {sources.length === 0 ? (
          <p className="summary-empty">
            {app ? `Nothing in ${label} mounts a folder or a volume.` : "Nothing is mounted."} Data written inside a container is lost when it's removed.
          </p>
        ) : (
          <div className="net-stack">
            <p className="summary-empty" role="status">
              {facts.join(" · ")}
            </p>
            <table className="kv mounts-table">
              <thead>
                <tr>
                  <th scope="col">Source</th>
                  <th scope="col">{app ? "Mounted by" : "Path in container"}</th>
                  <th scope="col">Also mounted by</th>
                  <th scope="col">
                    <span className="visually-hidden">Actions</span>
                  </th>
                </tr>
              </thead>
              <tbody>
                {sources.map((s) => (
                  <SourceRow key={s.key} s={s} app={app} />
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Section>
    </div>
  );
}
