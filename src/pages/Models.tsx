/**
 * Models (Labs flag `local-models`, docs: local-models): the model servers on this computer and
 * the models each keeps. A folding section per server that answers: its lamp, version, address and
 * OpenAI-style API, a warning when it listens beyond loopback without a key, and its models, each
 * with its size, context and a GPU fit lamp whose meter shows the memory it needs against the GPU's.
 * Test, Use for Quayside AI, Pull and Remove act on them; servers that aren't running fold into one
 * section saying where Quayside looked. Nothing is asked while the page is closed or hidden.
 */
import { useQueryClient } from "@tanstack/react-query";
import { BrainCircuit, Copy, Cpu, Download, FlaskConical, Globe, MoreHorizontal, Play, RotateCw, Sparkles, Trash2, TriangleExclamationPoint, X } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { Cell, Row, Table, TableBody, TableHeader } from "react-aria-components";
import { useNavigate, useSearchParams } from "react-router";
import { LayerBlocks } from "../components/ActivityPanel";
import { CopyButton } from "../components/DetailLayout";
import { PageHeading } from "../components/PageHeading";
import { Section } from "../components/Section";
import { Snippet } from "../components/Snippet";
import { Lamp } from "../components/status";
import { ActionMenu, Banner, Button, ConfirmDialog, EmptyState, IconButton, SkeletonRows, type MenuAction } from "../components/ui";
import { PullModelDialog, TestModelDialog, UseForAiDialog, type ModelTarget } from "../components/models/ModelDialogs";
import { useActivity, useJobs, type Job } from "../lib/activity";
import { useAi } from "../lib/ai";
import type { EngineErrorPayload } from "../lib/api";
import { useColumnLayout, type ColumnSpec } from "../lib/columns";
import { useFeatures, type Feature } from "../lib/features";
import { formatBytes, formatDateTime } from "../lib/format";
import { T, useT, type Translate } from "../lib/i18n";
import { SortableColumn, sortBy, TableFrame, useListState } from "../lib/list";
import {
  aiBlock,
  contextText,
  fitExplained,
  fitOf,
  foundServers,
  hostPort,
  missingServers,
  MODELS_KEY,
  modelFacts,
  modelsApi,
  pullOf,
  pullTargets,
  refOf,
  serverLamp,
  summary,
  usedForAi,
  useModels,
  type GpuSummary,
  type Model,
  type ModelsView,
  type Provider,
  type Server,
} from "../lib/models";

type ColumnId = "model" | "size" | "context" | "gpu" | "loaded" | "actions";
type ModelColumn = ColumnSpec & { id: ColumnId; label: string; className: string; sortable: boolean };

function modelColumns(t: Translate): ModelColumn[] {
  return [
    { id: "model", label: t("models.page.columns.model", "Model"), className: "", min: 168, max: 360, grow: 1, sortable: true },
    { id: "size", label: t("models.page.columns.size", "Size"), className: "", min: 72, max: 110, sortable: true, keep: true },
    { id: "context", label: t("models.page.columns.context", "Context"), className: "", min: 72, max: 100, hide: 2, sortable: true },
    { id: "gpu", label: t("models.page.columns.gpu", "GPU"), className: "", min: 176, max: 260, grow: 1, sortable: true },
    { id: "loaded", label: t("models.page.columns.loaded", "In memory"), className: "", min: 96, max: 180, hide: 1, sortable: true },
    { id: "actions", label: t("models.page.columns.actions", "Actions"), className: "col-actions-wide", fixed: true, sortable: false },
  ];
}

const FIT_RANK = { fits: 0, partly: 1, cpu: 2, unknown: 3 } as const;

/** When the server unloads a model, as a time of day. */
function untilText(until: string | undefined, t: Translate): string | null {
  if (!until) return null;
  const at = Date.parse(until);
  return Number.isFinite(at) ? t("models.page.loaded.until", "Until {{time}}", { time: new Date(at).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" }) }) : null;
}

/**
 * A model's GPU fit: the lamp and word, a meter of the memory it needs against the GPU's, and the
 * numbers. A model too big for the GPU fills the meter with the share the GPU holds and hatches
 * the rest, which runs on the CPU.
 */
function FitCell({ model, gpu }: { model: Model; gpu: GpuSummary | undefined }) {
  const fit = fitOf(model, gpu);
  const onGpu = fit.over ? (model.fit.onGpu ?? 0) : null;
  return (
    <span className="cell-primary models-fit" title={fitExplained(model)}>
      <Lamp spec={fit.lamp} />
      {fit.fill != null && (
        <span className="models-meter" data-tone={fit.lamp.tone} data-over={fit.over || undefined} aria-hidden="true">
          <span className="models-meter-fill" style={{ inlineSize: `${Math.max(2, Math.round((onGpu ?? fit.fill) * 100))}%` }} />
          {onGpu != null && <span className="models-meter-spill" />}
        </span>
      )}
      {fit.line && <span className="cell-sub">{fit.line}</span>}
    </span>
  );
}

/** A sentence from the backend with its environment variables, addresses and flags set in mono. */
function CodeSentence({ text }: { text: string }) {
  const parts = text.split(/([A-Za-z]+="[^"]*"|\b[A-Z][A-Z0-9]*_[A-Z0-9_]+\b|\b\d{1,3}(?:\.\d{1,3}){3}(?::\d+)?\b|--[a-z][a-z-]*)/);
  return (
    <>
      {parts.map((part, i) =>
        i % 2 === 1 ? (
          <span key={i} className="mono" translate="no">
            {part}
          </span>
        ) : (
          part
        ),
      )}
    </>
  );
}

/** One server's models: sortable, sized to their content, with Test and a menu on each row. */
function ModelTable({
  server,
  gpu,
  layout,
  onTest,
  onUse,
  onRemove,
}: {
  server: Server;
  gpu: GpuSummary | undefined;
  layout: ReturnType<typeof useColumnLayout<ModelColumn>>;
  onTest: (m: Model) => void;
  onUse: (m: Model) => void;
  onRemove: (m: Model) => void;
}) {
  const t = useT();
  const list = useListState<ColumnId>({ sort: "model" });
  const ai = useAi();
  const { notify } = useActivity();
  const columns = layout.columns;
  const rows = useMemo(
    () =>
      sortBy(server.models, list.sort, {
        model: (m) => m.id,
        size: (m) => m.sizeBytes ?? null,
        context: (m) => m.contextLength ?? null,
        gpu: (m) => FIT_RANK[m.fit.lamp] * 1e15 + (m.fit.needBytes ?? 0),
        loaded: (m) => (m.loaded ? 0 : 1),
      }),
    [server.models, list.sort],
  );
  const copy = (text: string, title: string) => void navigator.clipboard.writeText(text).then(() => notify({ tone: "ok", title }, "info"));

  const menuFor = (m: Model): MenuAction[] => {
    const inUse = usedForAi(ai.data, server, m.id);
    return [
      ...(m.kind === "chat"
        ? [
            inUse
              ? { id: "use", label: t("models.page.menu.inUse", "Quayside AI Uses It"), icon: Sparkles, disabled: true }
              : { id: "use", label: t("models.page.menu.use", "Use for Quayside AI…"), icon: Sparkles, disabled: !!aiBlock(ai.data, m) },
          ]
        : []),
      { id: "copy-name", label: t("models.page.menu.copyName", "Copy Model Name"), icon: Copy, separatorBefore: m.kind === "chat" },
      { id: "copy-api", label: t("models.page.menu.copyApi", "Copy API Address"), icon: Copy },
      server.manages
        ? { id: "remove", label: t("models.page.menu.remove", "Remove…"), icon: Trash2, danger: true, separatorBefore: true }
        : { id: "remove", label: t("models.page.menu.removeIn", "Remove in {{server}}", { server: server.name }), icon: Trash2, disabled: true, separatorBefore: true },
    ];
  };

  return (
    <TableFrame {...layout.containerProps}>
      <Table aria-label={t("models.page.table.label", "{{server}} models", { server: server.name })} className="table models-table" sortDescriptor={list.sort} onSortChange={list.setSort}>
        <TableHeader columns={columns} dependencies={[layout.columnProps]}>
          {(col) => (
            <SortableColumn id={col.id} className={col.className} allowsSorting={col.sortable} isRowHeader={col.id === "model"} {...layout.columnProps(col.id)}>
              {col.id === "actions" ? <span className="visually-hidden">{col.label}</span> : col.label}
            </SortableColumn>
          )}
        </TableHeader>
        <TableBody items={rows} dependencies={[columns, ai.data, gpu, t]}>
          {(m) => {
            const inUse = usedForAi(ai.data, server, m.id);
            const facts = modelFacts(m);
            return (
              <Row id={m.id} columns={columns} dependencies={[ai.data, gpu, t]} className="react-aria-Row row-enter">
                {(col) => {
                  switch (col.id) {
                    case "model":
                      return (
                        <Cell textValue={m.id}>
                          <span className="cell-primary">
                            <span className="models-name">
                              <span className="cell-title mono truncate" translate="no" title={m.id}>
                                {m.id}
                              </span>
                              {m.kind === "embedding" && (
                                <span className="tag" title={t("models.page.tags.embeddingHint", "Turns text into vectors for search. It doesn't answer prompts, so there's nothing to test.")}>
                                  {t("models.page.tags.embedding", "Embedding")}
                                </span>
                              )}
                              {inUse && (
                                <span className="tag" title={t("models.page.tags.aiHint", "Quayside's AI sends its questions to this model.")}>
                                  {t("models.page.tags.ai", "Quayside AI")}
                                </span>
                              )}
                            </span>
                            {facts && (
                              <span className="cell-sub truncate" title={facts}>
                                {facts}
                              </span>
                            )}
                          </span>
                        </Cell>
                      );
                    case "size":
                      return (
                        <Cell textValue={formatBytes(m.sizeBytes)}>
                          <span className="num">{m.sizeBytes ? formatBytes(m.sizeBytes) : ""}</span>
                        </Cell>
                      );
                    case "context":
                      // The cell's text keeps the digits as they are; its tooltip groups them.
                      return (
                        <Cell textValue={m.contextLength ? t("models.page.context.tokens", "{{count}} tokens", { count: String(m.contextLength) }) : ""}>
                          <span className="num" title={m.contextLength ? t("models.page.context.tokens", "{{count}} tokens", { count: m.contextLength }) : undefined}>
                            {contextText(m.contextLength)}
                          </span>
                        </Cell>
                      );
                    case "gpu":
                      return (
                        <Cell textValue={fitOf(m, gpu).lamp.label}>
                          <FitCell model={m} gpu={gpu} />
                        </Cell>
                      );
                    case "loaded":
                      return (
                        <Cell textValue={m.loaded ? t("models.page.loaded.label", "Loaded") : ""}>
                          {m.loaded ? (
                            <span className="cell-primary">
                              <Lamp spec={{ tone: "ok", label: t("models.page.loaded.label", "Loaded"), icon: Cpu }} />
                              {untilText(m.loaded.until, t) && <span className="cell-sub">{untilText(m.loaded.until, t)}</span>}
                            </span>
                          ) : null}
                        </Cell>
                      );
                    case "actions":
                      return (
                        <Cell>
                          <span className="row-actions models-actions">
                            {m.kind === "chat" && (
                              <Button size="sm" icon={Play} onPress={() => onTest(m)} aria-label={t("models.page.row.testLabel", "Test {{model}}", { model: m.id })}>
                                {t("models.page.row.test", "Test")}
                              </Button>
                            )}
                            <ActionMenu
                              label={t("models.page.row.actions", "Actions for {{model}}", { model: m.id })}
                              actions={menuFor(m)}
                              onAction={(id) => {
                                if (id === "use") onUse(m);
                                else if (id === "copy-name") copy(m.id, t("models.page.copied.name", "Copied model name"));
                                else if (id === "copy-api") copy(server.api, t("models.page.copied.api", "Copied API address"));
                                else if (id === "remove") onRemove(m);
                              }}
                              trigger={<IconButton size="sm" icon={MoreHorizontal} label={t("models.page.row.more", "More actions for {{model}}", { model: m.id })} />}
                            />
                          </span>
                        </Cell>
                      );
                  }
                }}
              </Row>
            );
          }}
        </TableBody>
      </Table>
    </TableFrame>
  );
}

/** A pull into this server that's running in Activity: its layers, as Activity shows them, and Cancel. */
function PullingRow({ job, model }: { job: Job; model: string }) {
  const t = useT();
  const { cancel } = useActivity();
  return (
    <li className="models-pulling-row">
      <span className="models-pulling-title">
        <T id="models.page.pulling.row" message="Pulling {{model}}" values={{ model: <span className="mono">{model}</span> }} />
      </span>
      <IconButton
        size="sm"
        icon={X}
        label={t("models.page.pulling.cancelLabel", "Cancel pulling {{model}}", { model })}
        tooltip={t("models.page.pulling.cancel", "Cancel")}
        onPress={() => cancel(job.id)}
      />
      <div className="models-pulling-progress">
        <LayerBlocks job={job} />
      </div>
    </li>
  );
}

function ServerSection({
  server,
  view,
  layout,
  pulling,
  onPull,
  onTest,
  onUse,
  onRemove,
}: {
  server: Server;
  view: ModelsView;
  layout: ReturnType<typeof useColumnLayout<ModelColumn>>;
  pulling: { job: Job; model: string }[];
  onPull: (p: Provider) => void;
  onTest: (t: ModelTarget) => void;
  onUse: (t: ModelTarget) => void;
  onRemove: (t: ModelTarget) => void;
}) {
  const t = useT();
  const running = server.state.kind === "running";
  const lamp = serverLamp(server);
  // "0.0.0.0:11434 and [::]:11434", joined a pair at a time so each language writes its own "and".
  const listens = (server.exposure?.listens ?? []).reduce((list, address) => (list ? t("models.page.exposure.and", "{{list}} and {{address}}", { list, address }) : address), "");
  return (
    <Section
      id={`server-${server.provider}`}
      elementId={`models-${server.provider}`}
      title={server.name}
      count={server.models.length || undefined}
      actions={
        server.manages && running ? (
          <Button
            size="sm"
            variant="quiet"
            icon={Download}
            onPress={() => onPull(server.provider)}
            aria-label={t("models.page.server.pullLabel", "Pull a Model into {{server}}…", { server: server.name })}
          >
            {t("models.page.server.pull", "Pull…")}
          </Button>
        ) : undefined
      }
    >
      <div className="models-server">
        <p className="models-server-line">
          <Lamp spec={lamp} />
          {server.version && <span className="subtle">{t("models.page.server.version", "Version {{version}}", { version: server.version })}</span>}
          {server.exposure ? (
            <span className="mono" translate="no" title={t("models.page.server.reachedAt", "Quayside reached it at {{address}}", { address: hostPort(server.address) })}>
              {server.exposure.listens.join(", ")}
            </span>
          ) : (
            <span className="mono" translate="no">
              {hostPort(server.address)}
            </span>
          )}
          {server.process && (
            <span className="subtle mono" translate="no">
              {server.process}
            </span>
          )}
        </p>
        {running && (
          <div className="models-api" data-copy-scope="">
            <span className="stencil">{t("models.page.server.api", "OpenAI-style API")}</span>
            <span className="mono models-api-value" translate="no" title={server.api}>
              {server.api}
            </span>
            <CopyButton value={server.api} label={t("models.page.server.copyApi", "Copy API address")} />
          </div>
        )}
        {server.exposure && (
          <Banner tone="warn" icon={Globe} title={t("models.page.exposure.title", "Other devices on your network can use {{server}}", { server: server.name })}>
            <p>
              <T id="models.page.exposure.listens" message="It listens on {{addresses}} and answers without a key." values={{ addresses: <span className="mono">{listens}</span> }} />{" "}
              <CodeSentence text={server.exposure.fix} /> {t("models.page.exposure.untouched", "Quayside doesn't change {{server}}'s settings.", { server: server.name })}
            </p>
            {server.exposure.snippet && <Snippet text={server.exposure.snippet} label={t("models.page.exposure.copyCommand", "Copy command")} />}
          </Banner>
        )}
        {server.state.kind === "needsKey" && (
          <Banner tone="info" icon={TriangleExclamationPoint} title={t("models.page.needsKey.title", "{{server}} asks for an API key", { server: server.name })} quiet>
            {server.note ?? t("models.page.needsKey.body", "Quayside can't list its models without one. Apps with the key still reach it.")}
          </Banner>
        )}
        {server.state.kind === "error" && (
          <Banner tone="danger" icon={TriangleExclamationPoint} title={t("models.page.server.readFailed", "Couldn't read {{server}}'s models", { server: server.name })}>
            {server.state.message}
          </Banner>
        )}
        {server.note && server.state.kind !== "needsKey" && <p className="subtle models-note">{server.note}</p>}
        {pulling.length > 0 && (
          <ul className="models-pulling" aria-label={t("models.page.pulling.list", "Pulling into {{server}}", { server: server.name })}>
            {pulling.map((p) => (
              <PullingRow key={p.job.id} job={p.job} model={p.model} />
            ))}
          </ul>
        )}
        {server.models.length > 0 ? (
          <ModelTable
            server={server}
            gpu={view.gpu}
            layout={layout}
            onTest={(model) => onTest({ server, model })}
            onUse={(model) => onUse({ server, model })}
            onRemove={(model) => onRemove({ server, model })}
          />
        ) : (
          running &&
          pulling.length === 0 && (
            <p className="muted models-empty">
              {server.manages ? (
                <>
                  {t("models.page.server.empty", "{{server}} has no models yet.", { server: server.name })}{" "}
                  <Button size="sm" variant="quiet" icon={Download} onPress={() => onPull(server.provider)}>
                    {t("models.page.pull", "Pull a Model…")}
                  </Button>
                </>
              ) : (
                t("models.page.server.emptyUnmanaged", "{{server}} has no models loaded or downloaded yet.", { server: server.name })
              )}
            </p>
          )
        )}
      </div>
    </Section>
  );
}

/** The servers that didn't answer, and where Quayside looked for each. */
function NotRunning({ servers, open }: { servers: Server[]; open: boolean }) {
  const t = useT();
  return (
    <Section id="not-running" elementId="models-not-running" title={t("models.page.notRunning.title", "Not running")} count={servers.length} defaultCollapsed={!open}>
      <ul className="models-missing" aria-label={t("models.page.notRunning.label", "Servers that aren't running")}>
        {servers.map((s) => (
          <li key={s.provider} className="models-missing-row">
            <Lamp spec={serverLamp(s)} hideLabel />
            <span className="models-missing-name">{s.name}</span>
            <span className="subtle">
              {s.note ?? (s.address ? (
                <T id="models.page.notRunning.nothingAt" message="Nothing answered at {{address}}" values={{ address: <span className="mono">{hostPort(s.address)}</span> }} />
              ) : (
                t("models.page.notRunning.notFound", "Not found")
              ))}
            </span>
          </li>
        ))}
      </ul>
    </Section>
  );
}

function ModelsOn() {
  const t = useT();
  const models = useModels();
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  // Model pulls running now: each reports its layers, which the server's row shows.
  const pulls = useJobs((jobs) => jobs.filter((j) => j.kind === "task" && j.status === "running" && j.progress));
  const ai = useAi();
  const [params, setParams] = useSearchParams();
  const [pullInto, setPullInto] = useState<Provider | null>(null);
  const [pullOpen, setPullOpen] = useState(false);
  const [testing, setTesting] = useState<ModelTarget | null>(null);
  const [using, setUsing] = useState<ModelTarget | null>(null);
  const [removing, setRemoving] = useState<ModelTarget | null>(null);
  const [checking, setChecking] = useState(false);
  const view = models.data;
  const found = foundServers(view);
  const missing = missingServers(view);
  const targets = pullTargets(view);
  const columns = useMemo(() => modelColumns(t), [t]);
  const layout = useColumnLayout("models", columns, [view], found.flatMap((s) => s.models.map((m) => `${s.provider}/${m.id}`)).join(","));

  // ?pull=1 opens Pull a Model, as the command palette does.
  const wantPull = params.get("pull") === "1";
  useEffect(() => {
    if (!wantPull || !view) return;
    setPullInto(null);
    setPullOpen(true);
    setParams(
      (p) => {
        p.delete("pull");
        return p;
      },
      { replace: true },
    );
  }, [wantPull, view, setParams]);

  const checkAgain = async () => {
    setChecking(true);
    try {
      queryClient.setQueryData(MODELS_KEY, await modelsApi.scan(true));
    } catch (e) {
      notify({ tone: "danger", title: t("models.page.scan.failed", "Couldn't look for model servers"), description: (e as EngineErrorPayload).message }, "failure");
    } finally {
      setChecking(false);
    }
  };

  const remove = async (target: ModelTarget) => {
    try {
      queryClient.setQueryData(MODELS_KEY, await modelsApi.remove(refOf(target.server), target.model.id));
      notify({ tone: "ok", title: t("models.page.remove.done", "Removed {{model}} from {{server}}", { model: target.model.id, server: target.server.name }) }, "success");
    } catch (e) {
      notify({ tone: "danger", title: t("models.page.remove.failed", "Couldn't remove {{model}}", { model: target.model.id }), description: (e as EngineErrorPayload).message }, "failure");
    }
  };

  const pullingInto = (s: Server) =>
    pulls.flatMap((job) => {
      const p = pullOf(job.title);
      return p && p.server === s.name ? [{ job, model: p.model }] : [];
    });

  const openPull = (p: Provider | null) => {
    setPullInto(p);
    setPullOpen(true);
  };
  const checked = view ? formatDateTime(Math.round(view.checkedMs / 1000)) : null;

  return (
    <div className="page models-page">
      <header className="page-header">
        <div className="page-title">
          <PageHeading icon={BrainCircuit}>{t("models.page.title", "Models")}</PageHeading>
          {view && <span className="page-meta">{summary(view)}</span>}
        </div>
        <div className="header-actions">
          <Button variant="quiet" icon={RotateCw} isPending={checking} onPress={() => void checkAgain()}>
            {t("models.page.checkAgain", "Check Again")}
          </Button>
          <Button variant="primary" icon={Download} isDisabled={!view} onPress={() => openPull(null)}>
            {t("models.page.pull", "Pull a Model…")}
          </Button>
        </div>
      </header>
      <p className="muted page-lede">
        {t("models.page.lede", "Model servers running on this computer, and the models each one keeps. Quayside asks them on 127.0.0.1, only while this page is open.")}
      </p>
      {view && (
        <p className="models-gpu" title={checked ? t("models.page.gpu.checked", "Checked {{time}}", { time: checked }) : undefined}>
          <Cpu size={14} aria-hidden="true" />
          {view.gpu ? (
            <span>
              <T
                id="models.page.gpu.loadsInto"
                message={{
                  shared: "Models load into the {{gpu}} and its {{memory}} of memory shared with the system.",
                  other: "Models load into the {{gpu}} and its {{memory}}.",
                }}
                values={{ select: view.gpu.shared ? "shared" : "dedicated", gpu: <strong>{view.gpu.name}</strong>, memory: formatBytes(view.gpu.memoryBytes) }}
              />
              {found.some((s) => s.models.length > 0) ? ` ${t("models.page.gpu.lampHint", "Each model's GPU lamp says whether it fits.")}` : ""}
            </span>
          ) : (
            <span>{t("models.page.gpu.none", "Quayside found no GPU with memory of its own, so these servers run models on the CPU.")}</span>
          )}
        </p>
      )}

      {models.isPending ? (
        <SkeletonRows rows={4} label={t("models.page.scan.looking", "Looking for model servers")} header />
      ) : models.error ? (
        <Banner
          tone="danger"
          icon={TriangleExclamationPoint}
          title={t("models.page.scan.failed", "Couldn't look for model servers")}
          actions={
            <Button size="sm" isPending={models.isRefetching} onPress={() => void models.refetch()}>
              {t("models.page.scan.retry", "Try Again")}
            </Button>
          }
        >
          {(models.error as unknown as EngineErrorPayload).message}
        </Banner>
      ) : (
        <div ref={layout.ref} className="models-servers" style={{ minWidth: 0 }}>
          {found.length === 0 && (
            <EmptyState
              art={<BrainCircuit size={22} aria-hidden="true" />}
              title={t("models.page.empty.title", "No model servers are running")}
              actions={
                <Button icon={RotateCw} isPending={checking} onPress={() => void checkAgain()}>
                  {t("models.page.checkAgain", "Check Again")}
                </Button>
              }
            >
              {t(
                "models.page.empty.body",
                "Start a model server on this computer, such as Ollama or LM Studio, and it shows here with its models, ready to test, pull into and use for Quayside's AI. Below is where Quayside looked.",
              )}
            </EmptyState>
          )}
          {found.map((s) => (
            <ServerSection
              key={s.provider}
              server={s}
              view={view!}
              layout={layout}
              pulling={pullingInto(s)}
              onPull={openPull}
              onTest={setTesting}
              onUse={setUsing}
              onRemove={setRemoving}
            />
          ))}
          {missing.length > 0 && <NotRunning servers={missing} open={found.length === 0} />}
        </div>
      )}

      <PullModelDialog isOpen={pullOpen} targets={targets} initial={pullInto} onClose={() => setPullOpen(false)} />
      <TestModelDialog
        target={testing}
        canUse={!!testing && !aiBlock(ai.data, testing.model) && !usedForAi(ai.data, testing.server, testing.model.id)}
        onClose={() => setTesting(null)}
        onUse={() => {
          setUsing(testing);
          setTesting(null);
        }}
      />
      <UseForAiDialog target={using} onClose={() => setUsing(null)} />
      <ConfirmDialog
        isOpen={!!removing}
        onOpenChange={(open) => !open && setRemoving(null)}
        options={
          removing && {
            title: t("models.page.remove.title", "Remove {{model}} from {{server}}?", { model: removing.model.id, server: removing.server.name }),
            confirmLabel: t("models.page.remove.confirm", "Remove"),
            body: (
              <p>
                {removing.model.sizeBytes
                  ? t("models.page.remove.deletesSize", "{{server}} deletes its copy, {{size}}.", { server: removing.server.name, size: formatBytes(removing.model.sizeBytes) })
                  : t("models.page.remove.deletes", "{{server}} deletes its copy.", { server: removing.server.name })}{" "}
                {t(
                  "models.page.remove.breaks",
                  { ai: "Apps and Quayside's AI that use it fail until it's pulled again.", other: "Apps that use it fail until it's pulled again." },
                  { select: usedForAi(ai.data, removing.server, removing.model.id) ? "ai" : "other" },
                )}
              </p>
            ),
          }
        }
        onConfirm={() => removing && void remove(removing)}
      />
    </div>
  );
}

/** What the page says while the flag is off, locked off by the organization, or can't run here. */
function ModelsOff({ feature }: { feature: Feature | undefined }) {
  const t = useT();
  const navigate = useNavigate();
  const locked = feature?.lock?.by === "policy" && feature.lock.rule !== "on";
  const unavailable = feature && !feature.available ? feature.reason : null;
  const title = locked
    ? t("models.page.off.lockedTitle", "Your organization turned off local models")
    : unavailable
      ? t("models.page.off.unavailableTitle", "Local models can't run here")
      : t("models.page.off.title", "Local models is off");
  return (
    <div className="page models-page">
      <header className="page-header">
        <div className="page-title">
          <PageHeading icon={BrainCircuit}>{t("models.page.title", "Models")}</PageHeading>
        </div>
      </header>
      <EmptyState
        art={<BrainCircuit size={22} aria-hidden="true" />}
        title={title}
        actions={
          !locked &&
          !unavailable && (
            <Button variant="primary" icon={FlaskConical} onPress={() => navigate("/settings?section=labs&confirm=local-models")}>
              {t("models.page.off.turnOn", "Turn On in Labs")}
            </Button>
          )
        }
      >
        {locked
          ? t("models.page.off.lockedBody", "Your organization's policy manages it, so it can't be turned on here.")
          : unavailable
            ? `${unavailable}.`
            : t(
                "models.page.off.body",
                "Turned on, Quayside finds Ollama, Docker Model Runner, LM Studio, Foundry Local, Podman AI Lab and llama.cpp servers on this computer, lists their models with whether each fits your GPU, tests them, pulls new ones and gives apps the models their compose files declare.",
              )}
      </EmptyState>
    </div>
  );
}

export function ModelsPage() {
  const t = useT();
  const { data } = useFeatures();
  const feature = data?.features.find((f) => f.id === "local-models");
  if (!data) {
    return (
      <div className="page models-page">
        <header className="page-header">
          <div className="page-title">
            <PageHeading icon={BrainCircuit}>{t("models.page.title", "Models")}</PageHeading>
          </div>
        </header>
        <SkeletonRows rows={4} label={t("models.page.loading", "Loading")} />
      </div>
    );
  }
  if (!feature?.active) return <ModelsOff feature={feature} />;
  return <ModelsOn />;
}
