import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Circle, CircleCheck, CircleX, Copy, Ellipsis, Eraser, FileSearch, Hammer, HardDrive, LoaderCircle, Play, Plus, Square, Trash } from "lucide-react";
import { lazy, Suspense, useState } from "react";
import { Button as AriaButton, Dialog, Heading, Modal, ModalOverlay } from "react-aria-components";
import { useSearchParams } from "react-router";
import { api, supportOf, type Builder, type BuilderNode, type EngineErrorPayload } from "../lib/api";
import { useActivity } from "../lib/activity";
import { buildkitApi, unsupportedReason } from "../lib/buildkit";
import { useEngine } from "../lib/engine";
import { formatBytes, formatRelative } from "../lib/format";
import { t, useT } from "../lib/i18n";
import { useDiskUsage, usePrune } from "../lib/queries";
import { useUi } from "../lib/ui";
import { Lamp, type LampSpec } from "./status";
import { ActionMenu, Button, DialogBody, SkeletonRows } from "./ui";

/** The dialog loads when someone opens it. */
const BuilderCreateDialog = lazy(() => import("./BuilderCreateDialog").then((m) => ({ default: m.BuilderCreateDialog })));

export function builderLamp(status: string): LampSpec {
  switch (status) {
    case "running":
      return { tone: "ok", label: t("builders.status.running", "Running"), icon: CircleCheck };
    case "booting":
      return { tone: "info", label: t("builders.status.booting", "Starting"), icon: LoaderCircle, spin: true };
    case "error":
      return { tone: "danger", label: t("builders.status.error", "Unreachable"), icon: CircleX };
    case "stopped":
      return { tone: "idle", label: t("builders.status.stopped", "Stopped"), icon: Circle };
    default:
      return { tone: "idle", label: t("builders.status.inactive", "Inactive"), icon: Circle };
  }
}

/** What a builder is, in one line: its driver, BuildKit version and node count. */
export function builderDetail(b: Builder): string {
  return [
    b.driver && t("builders.detail.driver", "{{driver}} driver", { driver: b.driver }),
    b.buildkit && `BuildKit ${b.buildkit}`,
    b.nodes > 1 && t("builders.detail.nodes", { one: "{{count}} node", other: "{{count}} nodes" }, { count: b.nodes }),
  ]
    .filter(Boolean)
    .join(" · ");
}

/** A builder a Docker context owns (the docker driver): it runs as long as its engine does. */
export const ownedByContext = (b: Pick<Builder, "driver">) => b.driver === "docker" || b.driver == null;

const lastBuilt = (b: Builder) => {
  const at = b.lastActivity ? Date.parse(b.lastActivity) : NaN;
  return Number.isNaN(at) ? null : t("builders.lastBuilt", "last built {{ago}}", { ago: formatRelative(at / 1000) });
};

function Settings({ label, rows }: { label: string; rows: { key: string; value: string }[] }) {
  if (rows.length === 0) return null;
  return (
    <div className="bk-dl-row">
      <dt>{label}</dt>
      <dd>
        <ul className="bk-list">
          {rows.map((r) => (
            <li key={r.key} className="mono truncate" title={`${r.key}=${r.value}`} translate="no">
              {r.key}
              <span className="subtle">={r.value}</span>
            </li>
          ))}
        </ul>
      </dd>
    </div>
  );
}

const gcWords = (g: BuilderNode["gc"][number]) =>
  [
    g.all ? t("builders.gc.everything", "Everything") : g.filters.length ? g.filters.join(", ") : t("builders.gc.unused", "Unused cache"),
    g.keepSeconds != null &&
      (g.keepSeconds >= 86_400
        ? t("builders.gc.keptDays", { one: "kept {{count}} day", other: "kept {{count}} days" }, { count: Math.round(g.keepSeconds / 86_400) })
        : t("builders.gc.keptHours", { one: "kept {{count}} hour", other: "kept {{count}} hours" }, { count: Math.round(g.keepSeconds / 3600) })),
    g.maxUsedBytes != null && t("builders.gc.maxUsed", "up to {{size}}", { size: formatBytes(g.maxUsedBytes) }),
    g.reservedBytes != null && t("builders.gc.reserved", "{{size}} reserved", { size: formatBytes(g.reservedBytes) }),
    g.minFreeBytes != null && t("builders.gc.minFree", "leaves {{size}} free", { size: formatBytes(g.minFreeBytes) }),
  ]
    .filter(Boolean)
    .join(", ");

/** Everything `docker buildx ls` says about a builder, node by node. */
export function BuilderInspect({ builder, onClose }: { builder: Builder | null; onClose: () => void }) {
  const t = useT();
  const b = builder;
  return (
    <ModalOverlay className="modal-overlay" isOpen={!!b} onOpenChange={(o) => !o && onClose()} isDismissable>
      <Modal className="modal modal-wide">
        <Dialog className="dialog bk-detail">
          {b && (
            <>
              <div className="dialog-header">
                <Heading slot="title" className="dialog-title mono" translate="no">
                  {b.name}
                </Heading>
                <p className="bk-status">
                  <Lamp spec={builderLamp(b.status)} />
                  <span className="subtle">{[builderDetail(b), b.current && t("builders.inspect.inUse", "in use"), lastBuilt(b)].filter(Boolean).join(" · ")}</span>
                </p>
              </div>
              <DialogBody className="bk-detail-body">
              {ownedByContext(b) && <p className="subtle">{t("builders.inspect.ownedByContext", "This builder belongs to a Docker context, so it runs as long as its engine does and can't be stopped or removed on its own.")}</p>}
              {(b.details ?? []).map((n) => (
                <section key={n.name} className="bk-pairs" aria-label={t("builders.inspect.node", "Node {{name}}", { name: n.name })}>
                  <h3 className="bk-subtitle">
                    <span className="mono" translate="no">
                      {n.name}
                    </span>
                    <Lamp spec={builderLamp(n.status)} />
                  </h3>
                  <dl className="bk-dl">
                    <div className="bk-dl-row">
                      <dt>{t("builders.inspect.endpoint", "Endpoint")}</dt>
                      <dd className="mono truncate" title={n.endpoint ?? ""} translate="no">
                        {n.endpoint ?? "—"}
                      </dd>
                    </div>
                    {n.buildkit && (
                      <div className="bk-dl-row">
                        {/* i18n-ignore: a product name on its own. */}
                        <dt>BuildKit</dt>
                        <dd className="mono">{n.buildkit}</dd>
                      </div>
                    )}
                    {n.platforms.length > 0 && (
                      <div className="bk-dl-row">
                        <dt>{t("builders.inspect.platforms", "Platforms")}</dt>
                        <dd className="mono bk-wrap" translate="no">
                          {n.platforms.join(", ")}
                        </dd>
                      </div>
                    )}
                    <Settings label={t("builders.inspect.driverOptions", "Driver options")} rows={n.driverOpts} />
                    {n.flags.length > 0 && (
                      <div className="bk-dl-row">
                        <dt>{t("builders.inspect.flags", "BuildKit flags")}</dt>
                        <dd className="mono bk-wrap" translate="no">
                          {n.flags.join(" ")}
                        </dd>
                      </div>
                    )}
                    <Settings label={t("builders.inspect.labels", "Labels")} rows={n.labels} />
                    {n.gc.length > 0 && (
                      <div className="bk-dl-row">
                        <dt>{t("builders.inspect.gc", "Cache cleanup")}</dt>
                        <dd>
                          <ul className="bk-list">
                            {n.gc.map((g, i) => (
                              <li key={i}>{gcWords(g)}</li>
                            ))}
                          </ul>
                        </dd>
                      </div>
                    )}
                    {n.error && (
                      <div className="bk-dl-row">
                        <dt>{t("builders.inspect.error", "Error")}</dt>
                        <dd>{n.error}</dd>
                      </div>
                    )}
                  </dl>
                </section>
              ))}
              </DialogBody>
              <div className="dialog-actions">
                <Button variant="primary" onPress={onClose}>
                  {t("builders.inspect.close", "Close")}
                </Button>
              </div>
            </>
          )}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

/**
 * The engine's BuildKit builders from `docker buildx ls`, with Create a Builder and each one's
 * actions, and its build cache with Clear Cache, under the build history.
 */
export function Builders() {
  const t = useT();
  const { activeInfo } = useEngine();
  const engine = activeInfo?.kind;
  const support = supportOf(activeInfo, "builds.cache");
  const available = support?.support === "available";
  const manageWhy = unsupportedReason(activeInfo, "builds.builders");
  const builders = useQuery({ queryKey: [engine, "builders"], queryFn: () => api.buildxBuilders(engine!), enabled: !!engine && available, staleTime: 30_000, retry: false });
  const usage = useDiskUsage();
  const cache = usage.data?.categories.find((c) => c.kind === "buildCache");
  const prune = usePrune("buildCache");
  const { confirm } = useUi();
  const { notify, runTask } = useActivity();
  const queryClient = useQueryClient();
  const [params, setParams] = useSearchParams();
  const creating = params.get("create") === "builder";
  const [inspecting, setInspecting] = useState<Builder | null>(null);
  if (!engine || !support) return null;

  const setCreating = (on: boolean) =>
    setParams(
      (p) => {
        const next = new URLSearchParams(p);
        if (on) next.set("create", "builder");
        else next.delete("create");
        return next;
      },
      { replace: true },
    );
  const refresh = () => void queryClient.invalidateQueries({ queryKey: [engine, "builders"] });
  const act = async (b: Builder, id: string) => {
    const name = b.name;
    const attempt = async (work: () => Promise<void>, done: string, failed: string) => {
      try {
        await work();
        notify({ tone: "ok", title: done }, "success");
      } catch (e) {
        notify({ tone: "danger", title: failed, description: (e as EngineErrorPayload).message }, "failure");
      } finally {
        refresh();
      }
    };
    if (id === "use") await attempt(() => buildkitApi.builderUse(engine, name), t("builders.use.done", "Builds use {{name}} now", { name }), t("builders.use.failed", "Couldn't switch to {{name}}", { name }));
    else if (id === "stop") await attempt(() => buildkitApi.builderStop(engine, name), t("builders.stop.done", "Stopped {{name}}", { name }), t("builders.stop.failed", "Couldn't stop {{name}}", { name }));
    else if (id === "start")
      runTask(engine, t("builders.start.job", "Start builder {{name}}", { name }), (jobId, onOutput) => buildkitApi.builderStart(engine, name, jobId, onOutput), {
        title: t("builders.start.done", "Started {{name}}", { name }),
        invalidate: ["builders"],
      });
    else if (id === "inspect") setInspecting(b);
    else if (id === "copy") void navigator.clipboard.writeText(name).then(() => notify({ tone: "ok", title: t("builders.copy.done", "Copied the builder's name") }, "info"));
    else if (id === "remove") {
      const body =
        b.driver === "docker-container"
          ? t("builders.remove.bodyContainer", "{{name}}'s BuildKit container and its build cache go. Images it put into the engine stay.", { name })
          : t("builders.remove.body", "{{name}}'s BuildKit and its build cache go. Images it put into the engine stay.", { name });
      const ok = await confirm({
        title: t("builders.remove.title", "Remove {{name}}?", { name }),
        body: b.current ? `${body} ${t("builders.remove.current", "Builds go back to the engine's own builder.")}` : body,
        confirmLabel: t("builders.remove.confirm", "Remove"),
      });
      if (ok) await attempt(() => buildkitApi.builderRemove(engine, name), t("builders.remove.done", "Removed {{name}}", { name }), t("builders.remove.failed", "Couldn't remove {{name}}", { name }));
    }
  };

  const clear = async () => {
    const ok = await confirm({
      title: t("builders.cache.clearTitle", "Clear the build cache?"),
      body: t("builders.cache.clearBody", "Cached build steps are deleted, so your next builds run every step again."),
      confirmLabel: t("builders.cache.clear", "Clear Cache"),
    });
    if (ok) prune.mutate();
  };

  return (
    <section className="builders" aria-labelledby="builders-title">
      <div className="bk-head">
        <h2 id="builders-title">{t("builders.title", "Builders")}</h2>
        {available && !manageWhy && (
          <Button size="sm" icon={Plus} onPress={() => setCreating(true)}>
            {t("builders.create", "Create Builder…")}
          </Button>
        )}
      </div>
      {support.support === "unsupported" ? (
        <p className="subtle">{support.reason}</p>
      ) : builders.isPending ? (
        <SkeletonRows rows={2} label={t("builders.finding", "Finding builders")} />
      ) : (
        <>
          {manageWhy && <p className="subtle">{manageWhy}</p>}
          <ul className="storage-rows">
            {builders.error ? (
              <li className="storage-row">
                <span className="subtle">{t("builders.listFailed", "Couldn't list builders: {{message}}", { message: builders.error.message })}</span>
              </li>
            ) : (
              builders.data.map((b) => {
                const own = !manageWhy && !ownedByContext(b);
                const actions = [
                  ...(!manageWhy && !b.current ? [{ id: "use", label: t("builders.action.use", "Use for Builds"), icon: CircleCheck }] : []),
                  ...(own && b.status !== "running" && b.status !== "booting" ? [{ id: "start", label: t("builders.action.start", "Start"), icon: Play }] : []),
                  ...(own && b.status === "running" ? [{ id: "stop", label: t("builders.action.stop", "Stop"), icon: Square }] : []),
                  { id: "inspect", label: t("builders.action.inspect", "Inspect…"), icon: FileSearch },
                  { id: "copy", label: t("builders.action.copy", "Copy Name"), icon: Copy },
                  ...(own ? [{ id: "remove", label: t("builders.action.remove", "Remove…"), icon: Trash, danger: true, separatorBefore: true }] : []),
                ];
                const detail = [builderDetail(b), lastBuilt(b)].filter(Boolean).join(" · ");
                return (
                  <li key={b.name} className="storage-row">
                    <span className="fact-icon" aria-hidden="true">
                      <Hammer size={16} />
                    </span>
                    <span className="storage-row-text">
                      <span className="storage-row-title">
                        <span className="mono truncate" translate="no">
                          {b.name}
                        </span>
                        {b.current && <span className="tag builder-tag">{t("builders.row.inUse", "In use")}</span>}
                      </span>
                      {detail && <span className="subtle">{detail}</span>}
                      {b.platforms.length > 0 && (
                        <span className="subtle mono builder-platforms" translate="no">
                          {b.platforms.join(", ")}
                        </span>
                      )}
                      {b.error && <span className="subtle builder-platforms">{b.error}</span>}
                    </span>
                    <span className="storage-row-size">
                      <Lamp spec={builderLamp(b.status)} />
                    </span>
                    <ActionMenu
                      label={t("builders.row.actions", "Actions for {{name}}", { name: b.name })}
                      actions={actions}
                      onAction={(id) => void act(b, id)}
                      trigger={
                        <AriaButton className="btn btn-icon btn-quiet btn-sm" aria-label={t("builders.row.more", "More actions for {{name}}", { name: b.name })}>
                          <Ellipsis size={16} aria-hidden="true" />
                        </AriaButton>
                      }
                    />
                  </li>
                );
              })
            )}
            <li className="storage-row">
              <span className="fact-icon" aria-hidden="true">
                <HardDrive size={16} />
              </span>
              <span className="storage-row-text">
                <span className="storage-row-title">{t("builders.cache.title", "Build cache")}</span>
                <span className="subtle">
                  {cache
                    ? t("builders.cache.entries", { one: "{{count}} cache entry", other: "{{count}} cache entries" }, { count: cache.count })
                    : usage.isPending
                      ? t("builders.cache.measuring", "Measuring…")
                      : t("builders.cache.notReported", "Not reported")}
                </span>
              </span>
              <span className="storage-row-size num">
                {cache?.sizeBytes != null ? formatBytes(cache.sizeBytes) : null}
                {(cache?.reclaimableBytes ?? 0) > 0 && <span className="storage-row-reclaim">{t("builders.cache.reclaimable", "{{size}} reclaimable", { size: formatBytes(cache?.reclaimableBytes) })}</span>}
              </span>
              <Button size="sm" variant="quiet" icon={Eraser} isDisabled={!cache?.sizeBytes} isPending={prune.isPending} onPress={() => void clear()}>
                {t("builders.cache.clear", "Clear Cache")}
              </Button>
            </li>
          </ul>
        </>
      )}
      <BuilderInspect builder={inspecting} onClose={() => setInspecting(null)} />
      {creating && !manageWhy && (
        <Suspense fallback={null}>
          <BuilderCreateDialog isOpen onClose={() => setCreating(false)} existing={(builders.data ?? []).map((b) => b.name)} />
        </Suspense>
      )}
    </section>
  );
}
