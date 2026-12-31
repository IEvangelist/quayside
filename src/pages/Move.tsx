import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowRight, Blocks, Boxes, Check, CircleCheck, CircleSlash, CircleX, HardDrive, Layers, LoaderCircle, TriangleExclamationPoint, Truck } from "lucide-react";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Checkbox, ToggleButton, ToggleButtonGroup } from "react-aria-components";
import { useNavigate, useSearchParams } from "react-router";
import { PageHeading } from "../components/PageHeading";
import { RefreshButton } from "../components/RefreshButton";
import { RemoteChip, useRemoteCheck } from "../components/RemoteEngines";
import { Banner, Button, EmptyState, SkeletonRows } from "../components/ui";
import { api, type EngineErrorPayload, type EngineKind, type MoveItemStatus, type MovePlan, type MoveRequest } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useEngine } from "../lib/engine";
import { formatBytes } from "../lib/format";
import { useT, type Translate } from "../lib/i18n";
import { askedPicks, moveAsk, moveSelection, setMoveState, useMoveState } from "../lib/move";
import { blockersOn, namesList } from "../lib/portability";
import { activeColumn, portabilityRemoteApi, remoteColumnId } from "../lib/portabilityRemote";
import { useUi } from "../lib/ui";
import { MoveReport, MoveVerdict, PortabilityBlockers, useMovePortability } from "../components/Portability";
import { DocsButton } from "../components/DocsButton";

const toggle = (set: Set<string>, key: string, on: boolean) => {
  const next = new Set(set);
  if (on) next.add(key);
  else next.delete(key);
  return next;
};

function Pick({
  name,
  detail,
  note,
  verdict,
  isSelected,
  isDisabled,
  onChange,
}: {
  name: string;
  detail?: ReactNode;
  note?: string | null;
  /** How it runs on the engine it's moving to. */
  verdict?: ReactNode;
  isSelected: boolean;
  isDisabled?: boolean;
  onChange: (on: boolean) => void;
}) {
  return (
    <li className="move-pick">
      <Checkbox className="checkbox" isSelected={isSelected} isDisabled={isDisabled} onChange={onChange}>
        {({ isSelected: on }) => (
          <>
            <span className="checkbox-box" aria-hidden="true">
              {on && <Check size={12} strokeWidth={3} />}
            </span>
            <span className="move-pick-text">
              <span className="move-pick-name mono">{name}</span>
              {detail && <span className="move-pick-detail">{detail}</span>}
              {note && <span className="move-pick-note">{note}</span>}
              {verdict}
            </span>
          </>
        )}
      </Checkbox>
    </li>
  );
}

function Section({ icon: Icon, title, empty, children }: { icon: typeof Blocks; title: string; empty: string; children: ReactNode[] }) {
  return (
    <section className="move-section" aria-label={title}>
      <h2 className="move-section-title">
        <Icon size={16} aria-hidden="true" /> {title}
      </h2>
      {children.length ? <ul className="move-list">{children}</ul> : <p className="subtle">{empty}</p>}
    </section>
  );
}

const statusIcon: Record<MoveItemStatus, ReactNode> = {
  pending: <span className="move-dot" aria-hidden="true" />,
  running: <LoaderCircle className="pull-spinner" size={16} aria-hidden="true" />,
  done: <CircleCheck size={16} aria-hidden="true" />,
  skipped: <CircleSlash size={16} aria-hidden="true" />,
  failed: <CircleX size={16} aria-hidden="true" />,
};

const statusLabel = (t: Translate): Record<MoveItemStatus, string> => ({
  pending: t("move.status.pending", "Waiting"),
  running: t("move.status.running", "Moving"),
  done: t("move.status.done", "Moved"),
  skipped: t("move.status.skipped", "Skipped"),
  failed: t("move.status.failed", "Failed"),
});
const kindLabel = (t: Translate) =>
  ({
    app: t("move.kind.app", "App"),
    container: t("move.kind.container", "Container"),
    volume: t("move.kind.volume", "Volume"),
    image: t("move.kind.image", "Image"),
  }) as const;

/** An engine a move reads from or writes to: one on this computer by kind, or a remote engine (`remote:<id>`). */
interface Place {
  id: string;
  kind: EngineKind;
  remote: string | null;
  name: string;
}

/** Move from and Move to: this computer's engines, then remote engines with their REMOTE chip. */
function PlacePicker({ label, value, places, onChange }: { label: string; value: string | null; places: Place[]; onChange: (id: string) => void }) {
  return (
    <ToggleButtonGroup
      className="segmented"
      aria-label={label}
      selectionMode="single"
      disallowEmptySelection
      selectedKeys={value ? [value] : []}
      onSelectionChange={(keys) => {
        const next = [...keys][0];
        if (next) onChange(String(next));
      }}
    >
      {places.map((p) => (
        <ToggleButton key={p.id} id={p.id} className="segment" data-remote={p.remote ? "" : undefined}>
          {p.name}
          {p.remote && <RemoteChip />}
        </ToggleButton>
      ))}
    </ToggleButtonGroup>
  );
}

/**
 * Before a move to or from a remote engine: what crosses SSH and how much, so a large volume isn't a
 * surprise. Image sizes come with the plan; volumes are counted as this opens, two at a time.
 */
function OverSsh({ source, target, plan, images, volumes }: { source: Place; target: Place; plan: MovePlan; images: string[]; volumes: string[] }) {
  const t = useT();
  const sizes = useQuery({
    queryKey: ["move-volume-sizes", source.id, volumes],
    queryFn: () => portabilityRemoteApi.volumeSizes(source.kind, source.remote, volumes),
    enabled: volumes.length > 0,
    staleTime: 60_000,
    retry: false,
  });
  const imageBytes = new Map(plan.images.map((i) => [i.reference, i.sizeBytes]));
  const counted = new Map((sizes.data ?? []).map((v) => [v.name, v]));
  const counting = volumes.length > 0 && sizes.isPending;
  const bytes = images.reduce((n, i) => n + (imageBytes.get(i) ?? 0), 0) + (sizes.data ?? []).reduce((n, v) => n + (v.sizeBytes ?? 0), 0);
  const remote = target.remote ? target : source;
  return (
    <div className="move-ssh" role="group" aria-labelledby="move-ssh-title">
      <h3 id="move-ssh-title" className="move-ssh-title">
        {t("move.ssh.title", "Over SSH")}
      </h3>
      <p>
        {source.remote && target.remote
          ? t("move.ssh.both", "Images and volumes go from {{from}} to {{to}} through this computer, over SSH both ways, so large ones take a while.", { from: source.name, to: target.name })
          : t("move.ssh.between", "Images and volumes cross SSH between this computer and {{name}}, so large ones take a while.", { name: remote.name })}{" "}
        {t("move.ssh.cancel", "The move shows each one as it goes, and Cancel stops it.")}
      </p>
      <ul className="move-ssh-list">
        {images.map((i) => {
          const size = imageBytes.get(i);
          return (
            <li key={`image-${i}`}>
              <Layers size={14} aria-hidden="true" />
              <span className="mono truncate" translate="no" title={i}>
                {i}
              </span>
              <span className="num subtle">{size != null ? formatBytes(size) : t("move.ssh.unknown", "Size not known")}</span>
            </li>
          );
        })}
        {volumes.map((v) => {
          const size = counted.get(v);
          return (
            <li key={`volume-${v}`}>
              <HardDrive size={14} aria-hidden="true" />
              <span className="mono truncate" translate="no" title={v}>
                {v}
              </span>
              <span className="num subtle" title={size?.error}>
                {counting ? t("move.ssh.counting", "Counting…") : size?.sizeBytes != null ? formatBytes(size.sizeBytes) : t("move.ssh.uncounted", "Couldn't count")}
              </span>
            </li>
          );
        })}
      </ul>
      <p className="move-ssh-total" aria-live="polite">
        {counting
          ? t("move.ssh.atLeast", "At least {{size}} in all, while Quayside counts the volumes.", { size: formatBytes(bytes) })
          : t("move.ssh.total", "{{size}} in all.", { size: formatBytes(bytes) })}
      </p>
    </div>
  );
}

/** Moves apps, containers, volumes and images from one engine to another, such as from Docker
 * Desktop's engine to WSL Containers or Podman, or to and from a remote engine over SSH.
 * `?from=` and `?to=` choose the engines, by kind or `remote:<id>`, as Move Here does. */
export function MovePage() {
  const { engines, active, remotes, select, selectRemote, refresh } = useEngine();
  const { runTask } = useActivity();
  const { confirm } = useUi();
  const t = useT();
  const navigate = useNavigate();
  const [params] = useSearchParams();
  const queryClient = useQueryClient();
  const move = useMoveState();
  // Remote engines' states, read once a minute at most, so one that stopped answering drops out.
  useRemoteCheck(remotes.length > 0);
  const ready = engines.filter((e) => e.state.kind === "ready");
  const places: Place[] = [
    ...ready.map((e) => ({ id: e.kind, kind: e.kind, remote: null, name: e.displayName })),
    // One that hasn't been checked yet is offered too; Move reaches it, or says why it can't.
    ...remotes.filter((r) => r.info.state.kind === "ready" || r.checkedMs == null).map((r) => ({ id: remoteColumnId(r.id), kind: r.kind, remote: r.id, name: r.name })),
  ];
  const placeOf = (id: string | null | undefined) => places.find((p) => p.id === id) ?? null;
  const current = activeColumn(active);
  const nameOf = (kind: EngineKind | null, remote?: string | null) =>
    (remote ? remotes.find((r) => r.id === remote)?.name : engines.find((e) => e.kind === kind)?.displayName) ?? t("move.theEngine", "the engine");

  // Move Here on the Engines page opens this page with the engines and what to move in the query.
  // From another engine into the one in use is the usual move, so start there. The engines asked
  // for (`?to=remote:<id>`) hold while the remote engines load; one Move can't use leaves its choice.
  const [ask] = useState(() => moveAsk(params));
  const asked = useRef(false);
  const [askedSource, setSource] = useState<string | null>(ask.from);
  const [askedTarget, setTarget] = useState<string | null>(ask.to);
  const wanted = placeOf(askedTarget);
  const source = placeOf(askedSource) ?? (wanted && wanted.id !== current ? placeOf(current) : null) ?? places.find((p) => p.id !== current && p.id !== wanted?.id) ?? places[0] ?? null;
  const target = (wanted && wanted.id !== source?.id ? wanted : null) ?? (current !== source?.id ? placeOf(current) : null) ?? places.find((p) => p.id !== source?.id) ?? null;

  const plan = useQuery({
    queryKey: ["move-plan", source?.id],
    queryFn: () => api.movePlan(source!.kind, source!.remote),
    enabled: !!source && !move.running,
    retry: false,
  });
  // A source that fails to list is now marked not responding; refresh so the choices drop it.
  useEffect(() => {
    if (plan.error) void refresh();
  }, [plan.error, refresh]);
  const [apps, setApps] = useState(new Set<string>());
  const [containers, setContainers] = useState(new Set<string>());
  const [volumes, setVolumes] = useState(new Set<string>());
  const [images, setImages] = useState(new Set<string>());
  useEffect(() => {
    setApps(new Set());
    setContainers(new Set());
    setVolumes(new Set());
    setImages(new Set());
  }, [source?.id]);
  // Ticks what Move Here asked for, once a plan read since this page opened has the engine it
  // asked to move from.
  useEffect(() => {
    if (asked.current || !plan.data || !ask.from || source?.id !== ask.from || !plan.isFetchedAfterMount || plan.isFetching) return;
    asked.current = true;
    const picks = askedPicks(plan.data, ask);
    setApps(new Set(picks.apps));
    setContainers(new Set(picks.containers));
    setImages(new Set(picks.images));
  }, [plan.data, plan.isFetchedAfterMount, plan.isFetching, ask, source?.id]);

  const selection = useMemo(() => (plan.data ? moveSelection(plan.data, apps, containers, volumes, images) : null), [plan.data, apps, containers, volumes, images]);
  const total = apps.size + containers.size + (selection?.volumes.size ?? 0) + (selection?.images.size ?? 0);
  // Each app's and container's verdict on the target, from its compose file or what the plan read.
  const reports = useMovePortability(plan.data);
  const chosen = [...[...apps].map((name) => ({ kind: "app" as const, name })), ...[...containers].map((name) => ({ kind: "container" as const, name }))].flatMap((item) => {
    const report = reports.get(`${item.kind}:${item.name}`);
    return report ? [{ ...item, report }] : [];
  });

  const start = async (data: MovePlan) => {
    if (!source || !target || !selection) return;
    const parts = [
      apps.size ? t("move.confirm.apps", { one: "{{count}} app", other: "{{count}} apps" }, { count: apps.size }) : null,
      containers.size ? t("move.confirm.containers", { one: "{{count}} container", other: "{{count}} containers" }, { count: containers.size }) : null,
      selection.volumes.size ? t("move.confirm.volumes", { one: "{{count}} volume", other: "{{count}} volumes" }, { count: selection.volumes.size }) : null,
      selection.images.size ? t("move.confirm.images", { one: "{{count}} image", other: "{{count}} images" }, { count: selection.images.size }) : null,
    ].filter((p): p is string => !!p);
    const title = t("move.confirm.title", "Move {{items}} to {{engine}}?", { items: parts.join(", "), engine: target.name });
    const body = t("move.confirm.body", "Quayside stops what moves on {{from}} and starts it on {{to}}. Nothing is deleted from {{from}}: start it there again to go back.", { from: source.name, to: target.name });
    const blocked = blockersOn(
      chosen.map((c) => ({ ...c.report, name: c.name })),
      target.id,
    );
    // Images and volumes that cross SSH, with their sizes, before anything moves.
    const ssh = (source.remote || target.remote) && selection.images.size + selection.volumes.size > 0 && (
      <OverSsh source={source} target={target} plan={data} images={[...selection.images]} volumes={[...selection.volumes]} />
    );
    const lead = t(
      "move.confirm.blocked",
      { one: "{{names}} won't start on {{engine}} as it's written.", other: "{{names}} won't start on {{engine}} as they're written." },
      { count: blocked.length, names: namesList(blocked.map((b) => b.name)), engine: target.name },
    );
    const ok = await confirm(
      blocked.length
        ? {
            title,
            body: (
              <>
                <PortabilityBlockers lead={`${lead} ${body}`} apps={blocked} />
                {ssh}
              </>
            ),
            confirmLabel: t("move.confirm.anyway", "Move Anyway"),
          }
        : {
            title,
            body: ssh ? (
              <div className="move-confirm">
                <p>{body}</p>
                {ssh}
              </div>
            ) : (
              body
            ),
            confirmLabel: t("move.confirm.move", "Move"),
          },
    );
    if (!ok) return;
    const request: MoveRequest = {
      source: source.kind,
      target: target.kind,
      ...(source.remote ? { sourceRemote: source.remote } : {}),
      ...(target.remote ? { targetRemote: target.remote } : {}),
      apps: [...apps],
      containers: [...containers],
      volumes: [...selection.volumes],
      images: [...selection.images],
    };
    setMoveState({ request, progress: null, running: true, error: null, jobId: null });
    runTask(
      target.kind,
      t("move.job.title", "Move to {{name}}", { name: target.name }),
      async (jobId, onOutput) => {
        setMoveState({ jobId });
        try {
          const done = await api.moveRun(request, jobId, (progress) => {
            setMoveState({ progress });
            if (progress.line) onOutput(progress.line);
          });
          setMoveState({ progress: done, running: false });
        } catch (e) {
          setMoveState({ running: false, error: (e as { message: string }).message });
          throw e;
        } finally {
          void queryClient.invalidateQueries({ queryKey: [source.kind] });
          void queryClient.invalidateQueries({ queryKey: ["move-plan", source.id] });
        }
      },
      { title: t("move.job.done", "Moved to {{name}}", { name: target.name }), invalidate: ["containers", "apps", "images", "volumes", "networks"] },
    );
  };

  const header = (
    <header className="page-header">
      <div className="page-title">
        <PageHeading icon={Truck}>{t("move.title", "Move to Another Engine")}</PageHeading>
        <span className="page-meta">{t("move.subtitle", "Bring apps, containers, volumes and images from one engine to another")}</span>
      </div>
      <div className="header-actions">
        {plan.data && !move.request && <RefreshButton watch={["move-plan", source?.id]} also={() => plan.refetch()} />}
        <DocsButton />
      </div>
    </header>
  );

  if (move.request) {
    const items = move.progress?.items ?? [];
    const counts = (s: MoveItemStatus) => items.filter((i) => i.status === s).length;
    const { source: fromKind, target: to, sourceRemote, targetRemote } = move.request;
    const toColumn = targetRemote ? remoteColumnId(targetRemote) : to;
    const statuses = statusLabel(t);
    const kinds = kindLabel(t);
    const [moved, failed, skipped] = [counts("done"), counts("failed"), counts("skipped")];
    const result =
      failed && skipped
        ? t("move.done.movedFailedSkipped", { one: "{{count}} item moved, {{failed}} failed, {{skipped}} skipped.", other: "{{count}} items moved, {{failed}} failed, {{skipped}} skipped." }, { count: moved, failed, skipped })
        : failed
          ? t("move.done.movedFailed", { one: "{{count}} item moved, {{failed}} failed.", other: "{{count}} items moved, {{failed}} failed." }, { count: moved, failed })
          : skipped
            ? t("move.done.movedSkipped", { one: "{{count}} item moved, {{skipped}} skipped.", other: "{{count}} items moved, {{skipped}} skipped." }, { count: moved, skipped })
            : t("move.done.moved", { one: "{{count}} item moved.", other: "{{count}} items moved." }, { count: moved });
    const stillThere = t("move.done.stillThere", "Everything is still on {{name}}, stopped; remove it there once you're happy.", { name: nameOf(fromKind, sourceRemote) });
    return (
      <div className="page">
        {header}
        <p className="move-route">
          {nameOf(fromKind, sourceRemote)} <ArrowRight size={14} aria-hidden="true" /> {nameOf(to, targetRemote)}
        </p>
        {move.error && (
          <Banner tone="danger" icon={TriangleExclamationPoint} title={t("move.stopped", "The move stopped")}>
            {move.error}
          </Banner>
        )}
        <ul className="move-items" aria-label={t("move.items.label", "What's moving")}>
          {items.map((i) => (
            <li key={`${i.kind}-${i.name}`} className="move-item" data-status={i.status}>
              {statusIcon[i.status]}
              <span className="move-item-text">
                <span>
                  <span className="subtle">{kinds[i.kind]}</span> <span className="mono">{i.name}</span>
                </span>
                {i.detail && <span className="move-pick-note">{i.detail}</span>}
              </span>
              <span className="move-item-status">{statuses[i.status]}</span>
            </li>
          ))}
          {!items.length && <SkeletonRows rows={3} label={t("move.items.loading", "Getting ready to move")} />}
        </ul>
        {move.running && move.progress?.line && <p className="move-line mono">{move.progress.line}</p>}
        <div className="move-footer">
          {move.running ? (
            <>
              <span className="subtle">{t("move.running", "Moving. You can leave this page; the move continues in Activity.")}</span>
              <Button isDisabled={!move.jobId} onPress={() => move.jobId && void api.cancelJob(move.jobId)}>
                {t("move.cancel", "Cancel")}
              </Button>
            </>
          ) : (
            <>
              <span className="subtle">{move.error ? stillThere : `${result} ${stillThere}`}</span>
              <Button variant="quiet" onPress={() => setMoveState({ request: null, progress: null, error: null, jobId: null })}>
                {t("move.again", "Move More")}
              </Button>
              {current !== toColumn ? (
                <Button
                  variant="primary"
                  onPress={async () => {
                    await (targetRemote ? selectRemote(targetRemote) : select(to));
                    navigate("/containers");
                  }}
                >
                  {t("move.use", "Use {{name}}", { name: nameOf(to, targetRemote) })}
                </Button>
              ) : (
                <Button variant="primary" onPress={() => navigate("/containers")}>
                  {t("move.goToContainers", "Go to Containers")}
                </Button>
              )}
            </>
          )}
        </div>
      </div>
    );
  }

  if (places.length < 2) {
    return (
      <div className="page">
        {header}
        <EmptyState
          title={t("move.empty.title", "Moving needs two engines that are ready")}
          actions={
            <Button size="sm" onPress={() => navigate("/settings?section=engines")}>
              {t("move.empty.openEngines", "Open Engines")}
            </Button>
          }
        >
          {t(
            "move.empty.body",
            "Quayside moves things between engines it can reach at the same time, like Docker Desktop's engine and Podman. Start the engine you're moving from, and the one you're moving to, from Settings > Engines.",
          )}{" "}
          {t("move.empty.remote", "A remote engine counts too.")}
        </EmptyState>
      </div>
    );
  }

  const data = plan.data;
  return (
    <div className="page">
      {header}
      <div className="move-engines">
        <PlacePicker label={t("move.from", "Move from")} value={source?.id ?? null} places={places} onChange={setSource} />
        <ArrowRight size={16} aria-hidden="true" />
        <PlacePicker label={t("move.to", "Move to")} value={target?.id ?? null} places={places.filter((p) => p.id !== source?.id)} onChange={setTarget} />
      </div>

      {plan.isPending ? (
        <SkeletonRows rows={5} label={t("move.plan.reading", "Reading what's on {{name}}", { name: source?.name ?? t("move.theEngine", "the engine") })} />
      ) : plan.error ? (
        <Banner
          tone="danger"
          icon={TriangleExclamationPoint}
          title={t("move.plan.error", "Couldn't read {{name}}", { name: source?.name ?? t("move.theEngine", "the engine") })}
          actions={
            <Button size="sm" onPress={() => void plan.refetch()}>
              {t("move.plan.retry", "Try Again")}
            </Button>
          }
        >
          {(plan.error as unknown as EngineErrorPayload).detail ?? plan.error.message}
        </Banner>
      ) : data && selection ? (
        <>
          <div className="move-grid">
            <Section icon={Blocks} title={t("move.apps.title", "Apps")} empty={t("move.apps.empty", "No Compose apps.")}>
              {data.apps.map((a) => (
                <Pick
                  key={a.name}
                  name={a.name}
                  detail={
                    a.running
                      ? t("move.apps.running", { one: "{{count}} service · running", other: "{{count}} services · running" }, { count: a.services.length })
                      : t("move.apps.services", { one: "{{count}} service", other: "{{count}} services" }, { count: a.services.length })
                  }
                  note={a.skip}
                  verdict={a.skip ? null : <MoveVerdict report={reports.get(`app:${a.name}`)} target={target?.id ?? null} />}
                  isDisabled={!!a.skip}
                  isSelected={apps.has(a.name)}
                  onChange={(on) => setApps(toggle(apps, a.name, on))}
                />
              ))}
            </Section>
            <Section icon={Boxes} title={t("move.containers.title", "Containers")} empty={t("move.containers.empty", "No containers outside apps.")}>
              {data.containers.map((c) => (
                <Pick
                  key={c.name}
                  name={c.name}
                  detail={c.running ? t("move.containers.running", "{{image}} · running", { image: c.image }) : c.image}
                  note={c.skip}
                  verdict={c.skip ? null : <MoveVerdict report={reports.get(`container:${c.name}`)} target={target?.id ?? null} />}
                  isDisabled={!!c.skip}
                  isSelected={containers.has(c.name)}
                  onChange={(on) => setContainers(toggle(containers, c.name, on))}
                />
              ))}
            </Section>
            <Section icon={HardDrive} title={t("move.volumes.title", "Volumes")} empty={t("move.volumes.empty", "No volumes.")}>
              {data.volumes.map((v) => {
                const with_ = selection.volumesWith.get(v.name);
                return (
                  <Pick
                    key={v.name}
                    name={v.name}
                    detail={v.usedBy.length ? t("move.volumes.usedBy", "Used by {{names}}", { names: v.usedBy.join(", ") }) : t("move.volumes.unused", "Not in use")}
                    note={with_ ? t("move.comesWith", "Comes with {{name}}", { name: with_ }) : null}
                    isDisabled={!!with_}
                    isSelected={selection.volumes.has(v.name)}
                    onChange={(on) => setVolumes(toggle(volumes, v.name, on))}
                  />
                );
              })}
            </Section>
            <Section icon={Layers} title={t("move.images.title", "Images")} empty={t("move.images.empty", "No tagged images.")}>
              {data.images.map((i) => {
                const with_ = selection.imagesWith.get(i.reference);
                return (
                  <Pick
                    key={i.reference}
                    name={i.reference}
                    detail={[i.sizeBytes != null ? formatBytes(i.sizeBytes) : null, i.usedBy.length ? t("move.images.usedBy", "used by {{names}}", { names: i.usedBy.join(", ") }) : null].filter(Boolean).join(" · ")}
                    note={with_ ? t("move.comesWith", "Comes with {{name}}", { name: with_ }) : null}
                    isDisabled={!!with_}
                    isSelected={selection.images.has(i.reference)}
                    onChange={(on) => setImages(toggle(images, i.reference, on))}
                  />
                );
              })}
            </Section>
          </div>
          {target && <MoveReport items={chosen} target={target.id} name={target.name} />}
          <div className="move-footer">
            <span className="subtle">
              {total
                ? selection.bytes
                  ? t(
                      "move.footer.selectedWithImages",
                      {
                        one: "{{count}} item, {{size}} of images. What moves is stopped on {{from}} and started on {{to}}; nothing is deleted.",
                        other: "{{count}} items, {{size}} of images. What moves is stopped on {{from}} and started on {{to}}; nothing is deleted.",
                      },
                      { count: total, size: formatBytes(selection.bytes), from: source?.name ?? "", to: target?.name ?? "" },
                    )
                  : t(
                      "move.footer.selected",
                      {
                        one: "{{count}} item. What moves is stopped on {{from}} and started on {{to}}; nothing is deleted.",
                        other: "{{count}} items. What moves is stopped on {{from}} and started on {{to}}; nothing is deleted.",
                      },
                      { count: total, from: source?.name ?? "", to: target?.name ?? "" },
                    )
                : t("move.footer.choose", "Choose what to move. Volumes and images an app or container uses come with it.")}
            </span>
            <Button variant="primary" icon={Truck} isDisabled={!total || !target} onPress={() => void start(data)}>
              {t("move.submit", "Move to {{name}}", { name: target?.name ?? "" })}
            </Button>
          </div>
        </>
      ) : null}
    </div>
  );
}
