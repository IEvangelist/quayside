import { useQuery } from "@tanstack/react-query";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { ArrowUpRight, Folder, FolderOpen, HardDrive, MemoryStick, Package, RotateCw, TriangleExclamationPoint, type LucideIcon } from "lucide-react";
import { useState, type ReactNode } from "react";
import { Link } from "react-aria-components";
import { useNavigate } from "react-router";
import { api, type MountScope, type MountSource, type MountUser } from "../lib/api";
import { useActiveKind } from "../lib/engine";
import { formatBytes } from "../lib/format";
import { T, useT, type Translate } from "../lib/i18n";
import { CopyButton } from "./DetailLayout";
import { Section } from "./Section";
import { Banner, Button, IconButton, SkeletonRows } from "./ui";

const kinds = (t: Translate): Record<MountSource["kind"], { label: string; icon: LucideIcon }> => ({
  bind: { label: t("mounts.kind.bind", "Folder"), icon: Folder },
  volume: { label: t("mounts.kind.volume", "Volume"), icon: HardDrive },
  anonymous: { label: t("mounts.kind.anonymous", "Anonymous volume"), icon: Package },
  tmpfs: { label: t("mounts.kind.tmpfs", "In memory"), icon: MemoryStick },
});

function sourceName(t: Translate, s: MountSource) {
  if (s.kind === "tmpfs") return "tmpfs";
  if (s.kind === "anonymous") return s.source ? s.source.slice(0, 12) : t("mounts.source.anonymous", "Created with the container");
  return s.source ?? "—";
}

/** True for a path on this PC that Explorer can open. */
const onThisPc = (s: MountSource) => s.kind === "bind" && !!s.host && !!s.source;

/** Named volume sizes are counted on request, since that means reading every file in them. */
function VolumeSize({ name }: { name: string }) {
  const t = useT();
  const engine = useActiveKind();
  const [asked, setAsked] = useState(false);
  const size = useQuery({ queryKey: [engine, "volume-size", name], queryFn: () => api.volumeSize(engine, name), enabled: asked, staleTime: 60_000, retry: false });
  if (size.data != null) return <span className="mount-size num">{formatBytes(size.data)}</span>;
  if (size.error)
    return (
      <span className="tag" data-tone="warn" title={size.error.message}>
        {t("mounts.size.unknown", "Size unknown")}
      </span>
    );
  return (
    <Button size="sm" variant="quiet" isPending={size.isFetching} onPress={() => setAsked(true)}>
      {t("mounts.size.measure", "Measure")}
    </Button>
  );
}

function Mode({ u }: { u: MountUser }) {
  const t = useT();
  return u.readOnly ? (
    <span className="tag" data-tone="warn">
      {t("mounts.user.readOnly", "Read-only")}
    </span>
  ) : null;
}

/** Who mounts a source and where: "web → /data" on screen, "web at /data" to a screen reader. */
function MountedAt({ who, target }: { who: ReactNode; target: string }) {
  return (
    <T
      id="mounts.user.at"
      message="{{who}}{{arrow}}{{#hidden}} at {{/hidden}}{{target}}"
      values={{
        who,
        arrow: (
          <span className="subtle" aria-hidden="true">
            →
          </span>
        ),
        hidden: (text) => <span className="visually-hidden">{text}</span>,
        target: (
          <code className="mono" translate="no">
            {target}
          </code>
        ),
      }}
    />
  );
}

function SourceRow({ s, app }: { s: MountSource; app: boolean }) {
  const t = useT();
  const navigate = useNavigate();
  const here = s.users.filter((u) => u.inScope);
  const elsewhere = s.users.filter((u) => !u.inScope);
  const { label, icon: Icon } = kinds(t)[s.kind];
  const name = sourceName(t, s);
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
            <span className="tag" data-tone="warn" title={t("mounts.missing.title", "Nothing is at this path on this PC. Engines usually create an empty folder in its place.")}>
              {t("mounts.missing.label", "Missing")}
            </span>
          )}
          {empty && (
            <span className="tag" data-tone="warn" title={t("mounts.emptyFolder.title", "The folder exists but has nothing in it.")}>
              {t("mounts.emptyFolder.label", "Empty")}
            </span>
          )}
          {s.kind === "bind" && !s.host && (
            <span className="tag" title={t("mounts.inEngine.title", "This path is inside the engine's Linux VM, not a folder on this PC.")}>
              {t("mounts.inEngine.label", "In the engine")}
            </span>
          )}
          {s.kind === "volume" && s.source && <VolumeSize name={s.source} />}
        </span>
      </th>
      <td>
        <ul className="mount-users">
          {here.map((u) => (
            <li key={`${u.containerId ?? u.service}-${u.target}`}>
              {app ? (
                <MountedAt
                  who={
                    <span className="mono" translate="no">
                      {u.service ?? u.container}
                    </span>
                  }
                  target={u.target}
                />
              ) : (
                <code className="mono" translate="no">
                  {u.target}
                </code>
              )}
              <Mode u={u} />
              {!u.containerId && <span className="muted">{t("mounts.user.notCreated", "Not created yet")}</span>}
            </li>
          ))}
        </ul>
      </td>
      <td>
        {elsewhere.length === 0 ? (
          <span className="muted">{s.kind === "tmpfs" || s.kind === "anonymous" ? t("mounts.others.onlyThis", "Only this container") : t("mounts.others.none", "No one else")}</span>
        ) : (
          <ul className="mount-users">
            {elsewhere.map((u) => (
              <li key={`${u.containerId ?? u.service}-${u.target}`}>
                <MountedAt
                  who={
                    u.containerId ? (
                      <Link className="link mono" href={`/containers/${encodeURIComponent(u.containerId)}`} translate="no">
                        {u.container}
                      </Link>
                    ) : (
                      <span className="mono" translate="no">
                        {u.project ? `${u.project}/` : ""}
                        {u.service}
                      </span>
                    )
                  }
                  target={u.target}
                />
                <Mode u={u} />
                {u.containerId && !u.running && <span className="muted">{t("mounts.user.stopped", "Stopped")}</span>}
              </li>
            ))}
          </ul>
        )}
      </td>
      <td className="kv-action">
        <span className="mount-actions">
          {onThisPc(s) && !missing && (
            <IconButton
              size="sm"
              icon={FolderOpen}
              label={t("mounts.action.reveal.label", "Show {{name}} in Explorer", { name })}
              tooltip={t("mounts.action.reveal.tooltip", "Show in Explorer")}
              onPress={() => void revealItemInDir(s.source!)}
            />
          )}
          {s.kind === "volume" && s.source && (
            <IconButton
              size="sm"
              icon={ArrowUpRight}
              label={t("mounts.action.openVolume.label", "Open volume {{name}}", { name })}
              tooltip={t("mounts.action.openVolume.tooltip", "Open volume")}
              onPress={() => navigate(`/volumes/${encodeURIComponent(s.source!)}`)}
            />
          )}
          {s.source && s.kind !== "anonymous" && <CopyButton value={s.source} label={s.kind === "bind" ? t("mounts.action.copyPath", "Copy path") : t("mounts.action.copyVolume", "Copy volume name")} />}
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
  const t = useT();
  const engine = useActiveKind();
  const query = useQuery({ queryKey: [engine, "mounts", scope], queryFn: () => api.mounts(engine, scope), staleTime: 5_000 });
  const app = scope.kind === "app";
  if (query.error)
    return (
      <Banner
        tone="danger"
        icon={TriangleExclamationPoint}
        title={t("mounts.error.title", "Couldn't read the mounts")}
        actions={
          <Button size="sm" onPress={() => void query.refetch()}>
            {t("mounts.error.retry", "Try Again")}
          </Button>
        }
      >
        {query.error.message}
      </Banner>
    );
  if (!query.data) return <SkeletonRows rows={3} label={t("mounts.loading", "Loading mounts")} />;
  const sources = query.data.sources;
  const shared = sources.filter((s) => s.users.some((u) => !u.inScope)).length;
  const flagged = sources.filter((s) => s.kind === "bind" && s.host && (!s.host.exists || (s.host.isDir && s.host.empty))).length;
  const facts = [
    t("mounts.facts.sources", { one: "{{count}} source", other: "{{count}} sources" }, { count: sources.length }),
    shared > 0 &&
      (app
        ? t("mounts.facts.sharedApp", { one: "{{count}} shared with containers outside the app", other: "{{count}} shared with containers outside the app" }, { count: shared })
        : t("mounts.facts.shared", { one: "{{count}} shared with other containers", other: "{{count}} shared with other containers" }, { count: shared })),
    flagged > 0 && t("mounts.facts.flagged", { one: "{{count}} folder missing or empty", other: "{{count}} folders missing or empty" }, { count: flagged }),
  ].filter(Boolean);
  return (
    <div className="summary">
      <Section
        id="mounts"
        title={t("mounts.title", "Mounts")}
        count={sources.length || undefined}
        actions={
          <Button size="sm" variant="quiet" icon={RotateCw} isPending={query.isRefetching} onPress={() => void query.refetch()}>
            {t("mounts.refresh", "Refresh")}
          </Button>
        }
      >
        {sources.length === 0 ? (
          <p className="summary-empty">
            {app
              ? t("mounts.none.app", "Nothing in {{app}} mounts a folder or a volume. Data written inside a container is lost when it's removed.", { app: label })
              : t("mounts.none.container", "Nothing is mounted. Data written inside a container is lost when it's removed.")}
          </p>
        ) : (
          <div className="net-stack">
            <p className="summary-empty" role="status">
              {facts.join(" · ")}
            </p>
            <table className="kv mounts-table">
              <thead>
                <tr>
                  <th scope="col">{t("mounts.column.source", "Source")}</th>
                  <th scope="col">{app ? t("mounts.column.mountedBy", "Mounted by") : t("mounts.column.path", "Path in container")}</th>
                  <th scope="col">{t("mounts.column.alsoMountedBy", "Also mounted by")}</th>
                  <th scope="col">
                    <span className="visually-hidden">{t("mounts.column.actions", "Actions")}</span>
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
