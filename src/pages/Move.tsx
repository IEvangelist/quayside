import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowRight, Blocks, Boxes, Check, CircleCheck, CircleSlash, CircleX, HardDrive, Layers, LoaderCircle, RefreshCw, TriangleExclamationPoint, Truck } from "lucide-react";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Checkbox } from "react-aria-components";
import { useNavigate, useSearchParams } from "react-router";
import { PageHeading } from "../components/PageHeading";
import { Banner, Button, EmptyState, Segmented, SkeletonRows } from "../components/ui";
import { api, type EngineErrorPayload, type EngineKind, type MoveItemStatus, type MovePlan, type MoveRequest } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useEngine } from "../lib/engine";
import { formatBytes, pluralize } from "../lib/format";
import { askedPicks, moveAsk, moveSelection, setMoveState, useMoveState } from "../lib/move";
import { blockersOn, namesList } from "../lib/portability";
import { useUi } from "../lib/ui";
import { MoveReport, MoveVerdict, PortabilityBlockers, useMovePortability } from "../components/Portability";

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

const statusLabel: Record<MoveItemStatus, string> = { pending: "Waiting", running: "Moving", done: "Moved", skipped: "Skipped", failed: "Failed" };
const kindLabel = { app: "App", container: "Container", volume: "Volume", image: "Image" } as const;

/** Moves apps, containers, volumes and images from one engine to another, such as from Docker
 * Desktop's engine to WSL Containers or Podman. */
export function MovePage() {
  const { engines, active, select, refresh } = useEngine();
  const { runTask } = useActivity();
  const { confirm } = useUi();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const move = useMoveState();
  const ready = engines.filter((e) => e.state.kind === "ready");
  const nameOf = (kind: EngineKind | null) => engines.find((e) => e.kind === kind)?.displayName ?? "the engine";
  // Move Here on the Engines page opens this page with the engines and what to move in the query.
  const [params] = useSearchParams();
  const [ask] = useState(() => moveAsk(params, ready.map((e) => e.kind)));
  const asked = useRef(false);

  // From another ready engine into the one in use is the usual move, so start there.
  const [source, setSource] = useState<EngineKind | null>(() => ask.from ?? ready.find((e) => e.kind !== active?.kind)?.kind ?? ready[0]?.kind ?? null);
  const [target, setTarget] = useState<EngineKind | null>(() => ask.to ?? (active && ready.some((e) => e.kind === active.kind) ? active.kind : null));
  useEffect(() => {
    if (source && target === source) setTarget(ready.find((e) => e.kind !== source)?.kind ?? null);
    if (!target && source) setTarget(ready.find((e) => e.kind !== source)?.kind ?? null);
  }, [source, target, ready]);

  const plan = useQuery({ queryKey: ["move-plan", source], queryFn: () => api.movePlan(source!), enabled: !!source && !move.running, retry: false });
  // A source that fails to list is now marked not responding; refresh so the choices drop it.
  useEffect(() => {
    if (plan.error) void refresh();
  }, [plan.error, refresh]);
  useEffect(() => {
    if (source && !ready.some((e) => e.kind === source)) setSource(ready.find((e) => e.kind !== active?.kind)?.kind ?? ready[0]?.kind ?? null);
  }, [source, ready, active]);
  const [apps, setApps] = useState(new Set<string>());
  const [containers, setContainers] = useState(new Set<string>());
  const [volumes, setVolumes] = useState(new Set<string>());
  const [images, setImages] = useState(new Set<string>());
  useEffect(() => {
    setApps(new Set());
    setContainers(new Set());
    setVolumes(new Set());
    setImages(new Set());
  }, [source]);
  // Ticks what Move Here asked for, once a plan read since this page opened has its engine.
  useEffect(() => {
    if (asked.current || !plan.data || plan.data.source !== ask.from || !plan.isFetchedAfterMount || plan.isFetching) return;
    asked.current = true;
    const picks = askedPicks(plan.data, ask);
    setApps(new Set(picks.apps));
    setContainers(new Set(picks.containers));
    setImages(new Set(picks.images));
  }, [plan.data, plan.isFetchedAfterMount, plan.isFetching, ask]);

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
    const parts = [pluralize(apps.size, "app"), pluralize(containers.size, "container"), pluralize(selection.volumes.size, "volume"), pluralize(selection.images.size, "image")].filter(
      (p) => !p.startsWith("0 "),
    );
    const body = `Quayside stops what moves on ${nameOf(source)} and starts it on ${nameOf(target)}. Nothing is deleted from ${nameOf(source)}: start it there again to go back.`;
    const blocked = blockersOn(
      chosen.map((c) => ({ ...c.report, name: c.name })),
      target,
    );
    const ok = await confirm(
      blocked.length
        ? {
            title: `Move ${parts.join(", ")} to ${nameOf(target)}?`,
            body: <PortabilityBlockers lead={`${namesList(blocked.map((b) => b.name))} won't start on ${nameOf(target)} as ${blocked.length === 1 ? "it's" : "they're"} written. ${body}`} apps={blocked} />,
            confirmLabel: "Move Anyway",
          }
        : { title: `Move ${parts.join(", ")} to ${nameOf(target)}?`, body, confirmLabel: "Move" },
    );
    if (!ok) return;
    const request: MoveRequest = { source, target, apps: [...apps], containers: [...containers], volumes: [...selection.volumes], images: [...selection.images] };
    setMoveState({ request, progress: null, running: true, error: null, jobId: null });
    runTask(
      target,
      `Move to ${nameOf(target)}`,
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
          void queryClient.invalidateQueries({ queryKey: [source] });
          void queryClient.invalidateQueries({ queryKey: ["move-plan", data.source] });
        }
      },
      { title: `Moved to ${nameOf(target)}`, invalidate: ["containers", "apps", "images", "volumes", "networks"] },
    );
  };

  const header = (
    <header className="page-header">
      <div className="page-title">
        <PageHeading>Move to Another Engine</PageHeading>
        <span className="page-meta">Bring apps, containers, volumes and images from one engine to another</span>
      </div>
      {plan.data && !move.request && (
        <div className="header-actions">
          <Button variant="quiet" icon={RefreshCw} isPending={plan.isRefetching} onPress={() => void plan.refetch()}>
            Refresh
          </Button>
        </div>
      )}
    </header>
  );

  if (move.request) {
    const items = move.progress?.items ?? [];
    const counts = (s: MoveItemStatus) => items.filter((i) => i.status === s).length;
    const to = move.request.target;
    return (
      <div className="page">
        {header}
        <p className="move-route">
          {nameOf(move.request.source)} <ArrowRight size={14} aria-hidden="true" /> {nameOf(to)}
        </p>
        {move.error && (
          <Banner tone="danger" icon={TriangleExclamationPoint} title="The move stopped">
            {move.error}
          </Banner>
        )}
        <ul className="move-items" aria-label="What's moving">
          {items.map((i) => (
            <li key={`${i.kind}-${i.name}`} className="move-item" data-status={i.status}>
              {statusIcon[i.status]}
              <span className="move-item-text">
                <span>
                  <span className="subtle">{kindLabel[i.kind]}</span> <span className="mono">{i.name}</span>
                </span>
                {i.detail && <span className="move-pick-note">{i.detail}</span>}
              </span>
              <span className="move-item-status">{statusLabel[i.status]}</span>
            </li>
          ))}
          {!items.length && <SkeletonRows rows={3} label="Getting ready to move" />}
        </ul>
        {move.running && move.progress?.line && <p className="move-line mono">{move.progress.line}</p>}
        <div className="move-footer">
          {move.running ? (
            <>
              <span className="subtle">Moving. You can leave this page; the move continues in Activity.</span>
              <Button isDisabled={!move.jobId} onPress={() => move.jobId && void api.cancelJob(move.jobId)}>
                Cancel
              </Button>
            </>
          ) : (
            <>
              <span className="subtle">
                {move.error ? "" : `${pluralize(counts("done"), "item")} moved${counts("failed") ? `, ${counts("failed")} failed` : ""}${counts("skipped") ? `, ${counts("skipped")} skipped` : ""}. `}
                Everything is still on {nameOf(move.request.source)}, stopped; remove it there once you're happy.
              </span>
              <Button variant="quiet" onPress={() => setMoveState({ request: null, progress: null, error: null, jobId: null })}>
                Move More
              </Button>
              {active?.kind !== to ? (
                <Button
                  variant="primary"
                  onPress={async () => {
                    await select(to);
                    navigate("/containers");
                  }}
                >
                  Use {nameOf(to)}
                </Button>
              ) : (
                <Button variant="primary" onPress={() => navigate("/containers")}>
                  Go to Containers
                </Button>
              )}
            </>
          )}
        </div>
      </div>
    );
  }

  if (ready.length < 2) {
    return (
      <div className="page">
        {header}
        <EmptyState
          title="Moving needs two engines that are ready"
          actions={
            <Button size="sm" onPress={() => navigate("/settings?section=engines")}>
              Open Engines
            </Button>
          }
        >
          Quayside moves things between engines it can reach at the same time, like Docker Desktop's engine and Podman. Start the engine you're moving from, and the one you're moving to, from Settings &gt;
          Engines.
        </EmptyState>
      </div>
    );
  }

  const options = ready.map((e) => ({ id: e.kind, label: e.displayName }));
  const data = plan.data;
  return (
    <div className="page">
      {header}
      <div className="move-engines">
        <Segmented label="Move from" value={source ?? ready[0].kind} options={options} onChange={setSource} />
        <ArrowRight size={16} aria-hidden="true" />
        <Segmented label="Move to" value={target ?? options.find((o) => o.id !== source)?.id ?? ready[0].kind} options={options.filter((o) => o.id !== source)} onChange={setTarget} />
      </div>

      {plan.isPending ? (
        <SkeletonRows rows={5} label={`Reading what's on ${nameOf(source)}`} />
      ) : plan.error ? (
        <Banner tone="danger" icon={TriangleExclamationPoint} title={`Couldn't read ${nameOf(source)}`} actions={<Button size="sm" onPress={() => void plan.refetch()}>Try Again</Button>}>
          {(plan.error as unknown as EngineErrorPayload).detail ?? plan.error.message}
        </Banner>
      ) : data && selection ? (
        <>
          <div className="move-grid">
            <Section icon={Blocks} title="Apps" empty="No Compose apps.">
              {data.apps.map((a) => (
                <Pick
                  key={a.name}
                  name={a.name}
                  detail={`${pluralize(a.services.length, "service")}${a.running ? " · running" : ""}`}
                  note={a.skip}
                  verdict={a.skip ? null : <MoveVerdict report={reports.get(`app:${a.name}`)} target={target} />}
                  isDisabled={!!a.skip}
                  isSelected={apps.has(a.name)}
                  onChange={(on) => setApps(toggle(apps, a.name, on))}
                />
              ))}
            </Section>
            <Section icon={Boxes} title="Containers" empty="No containers outside apps.">
              {data.containers.map((c) => (
                <Pick
                  key={c.name}
                  name={c.name}
                  detail={`${c.image}${c.running ? " · running" : ""}`}
                  note={c.skip}
                  verdict={c.skip ? null : <MoveVerdict report={reports.get(`container:${c.name}`)} target={target} />}
                  isDisabled={!!c.skip}
                  isSelected={containers.has(c.name)}
                  onChange={(on) => setContainers(toggle(containers, c.name, on))}
                />
              ))}
            </Section>
            <Section icon={HardDrive} title="Volumes" empty="No volumes.">
              {data.volumes.map((v) => {
                const with_ = selection.volumesWith.get(v.name);
                return (
                  <Pick
                    key={v.name}
                    name={v.name}
                    detail={v.usedBy.length ? `Used by ${v.usedBy.join(", ")}` : "Not in use"}
                    note={with_ ? `Comes with ${with_}` : null}
                    isDisabled={!!with_}
                    isSelected={selection.volumes.has(v.name)}
                    onChange={(on) => setVolumes(toggle(volumes, v.name, on))}
                  />
                );
              })}
            </Section>
            <Section icon={Layers} title="Images" empty="No tagged images.">
              {data.images.map((i) => {
                const with_ = selection.imagesWith.get(i.reference);
                return (
                  <Pick
                    key={i.reference}
                    name={i.reference}
                    detail={[i.sizeBytes != null ? formatBytes(i.sizeBytes) : null, i.usedBy.length ? `used by ${i.usedBy.join(", ")}` : null].filter(Boolean).join(" · ")}
                    note={with_ ? `Comes with ${with_}` : null}
                    isDisabled={!!with_}
                    isSelected={selection.images.has(i.reference)}
                    onChange={(on) => setImages(toggle(images, i.reference, on))}
                  />
                );
              })}
            </Section>
          </div>
          {target && <MoveReport items={chosen} target={target} />}
          <div className="move-footer">
            <span className="subtle">
              {total
                ? `${pluralize(total, "item")}${selection.bytes ? `, ${formatBytes(selection.bytes)} of images` : ""}. What moves is stopped on ${nameOf(source)} and started on ${nameOf(target)}; nothing is deleted.`
                : "Choose what to move. Volumes and images an app or container uses come with it."}
            </span>
            <Button variant="primary" icon={Truck} isDisabled={!total || !target} onPress={() => void start(data)}>
              Move to {nameOf(target)}
            </Button>
          </div>
        </>
      ) : null}
    </div>
  );
}
