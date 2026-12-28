import { useQuery } from "@tanstack/react-query";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { Ban, Check, ChevronDown, CircleCheck, CircleSlash, CircleX, FileCode, FolderOpen, Hammer, Info, Layers, RotateCw, Square, TriangleExclamationPoint } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import {
  Breadcrumb,
  Breadcrumbs,
  Button as AriaButton,
  Cell,
  Checkbox,
  Link,
  ListBox,
  ListBoxItem,
  Popover,
  Row,
  Select,
  SelectValue,
  Tab,
  Table,
  TableBody,
  TableHeader,
  TabList,
  TabPanel,
  Tabs,
  type Key,
} from "react-aria-components";
import { useNavigate, useSearchParams } from "react-router";
import { ContainerArt } from "../components/art";
import { BakeGraph, dockerfileWords } from "../components/BakeGraph";
import { StepTrack, targetLamp, trackWords } from "../components/BakeParts";
import { Collapsible, FocusToggle, useDetailFocus } from "../components/DetailFocus";
import { CopyButton, DetailHeader, MetaItem } from "../components/DetailLayout";
import { Lamp } from "../components/status";
import { Banner, Button, EmptyState, IconButton, SkeletonRows } from "../components/ui";
import { api, engineNames, type EngineKind } from "../lib/api";
import { useActivity } from "../lib/activity";
import {
  baseName,
  chooseBake,
  rememberBake,
  runTargets,
  sourceKey,
  unsupportedReason,
  useBakeDefinition,
  useBakeRun,
  useStartBake,
  type BakeDefinition,
  type BakeRequest,
  type BakeSource,
  type RunReport,
  type TargetRun,
} from "../lib/buildkit";
import { useColumnLayout, type ColumnSpec } from "../lib/columns";
import { useActiveKind, useEngine } from "../lib/engine";
import { pluralize } from "../lib/format";
import { SelectCheckbox, SortableColumn, TableFrame } from "../lib/list";
import { useUi } from "../lib/ui";

/** "Read in 0.8 s", "Read in 120 ms". */
const readTime = (ms: number) => (ms < 1000 ? `${ms} ms` : `${(ms / 1000).toFixed(1)} s`);

const words = (items: string[]) => (items.length < 2 ? (items[0] ?? "") : `${items.slice(0, -1).join(", ")} and ${items[items.length - 1]}`);

/**
 * Which targets a run asks for: nothing for the default group, a group's name when the choice is
 * exactly that group, or the targets themselves.
 */
export function askedFor(def: BakeDefinition, chosen: string[] | null): string[] {
  if (chosen === null) return [];
  const same = (a: string[], b: string[]) => a.length === b.length && a.every((x) => b.includes(x));
  const group = def.groups.find((g) => g.name !== "default" && same(g.targets, chosen));
  if (def.groups.some((g) => g.name === "default") && same(def.defaultTargets, chosen)) return [];
  return group ? [group.name] : [...chosen].sort();
}

function RunBanner({ run, report, folder }: { run: { status: string; error: { message: string } | null; startedMs: number }; report: RunReport | null; folder: string }) {
  const navigate = useNavigate();
  if (run.status === "running" || !report) return null;
  const built = report.targets.filter((t) => t.status === "succeeded");
  const failed = report.targets.filter((t) => t.status === "failed");
  const steps = report.targets.reduce((sum, t) => sum + trackWords(t.progress).total, 0);
  const cached = report.targets.reduce((sum, t) => sum + trackWords(t.progress).cached, 0);
  if (run.status === "succeeded") {
    return (
      <Banner
        tone="ok"
        icon={CircleCheck}
        title={`Baked ${words(built.map((t) => t.name))}`}
        actions={
          <Button size="sm" icon={Hammer} onPress={() => navigate("/builds")}>
            View Builds
          </Button>
        }
      >
        {steps > 0 ? `${cached} of ${pluralize(steps, "step")} came from the cache.` : null} Each target is in the build history with its steps and log.
      </Banner>
    );
  }
  if (run.status === "cancelled") {
    return (
      <Banner tone="info" icon={CircleSlash} title="The bake was stopped">
        Targets that finished first kept their images. Each target's build in the history says how far it got.
      </Banner>
    );
  }
  const first = failed[0];
  const why = first?.progress.error ?? report.error ?? run.error?.message ?? "";
  return (
    <Banner
      tone="danger"
      icon={CircleX}
      title={first ? `${first.name} failed` : `Bake couldn't build ${baseName(folder)}`}
      actions={
        first && (
          <Button size="sm" icon={Hammer} onPress={() => navigate(`/builds/${first.build}`)}>
            View the Build of {first.name}
          </Button>
        )
      }
    >
      {why && !/[.!?]$/.test(why) ? `${why}.` : why}
      {built.length > 0 && ` ${words(built.map((t) => t.name))} built before it failed.`}
    </Banner>
  );
}

const TARGET_COLUMNS: (ColumnSpec & { label: string; className: string })[] = [
  { id: "check", label: "Choose", className: "col-check", fixed: true },
  { id: "name", label: "Target", className: "", min: 140, max: 320, grow: 1 },
  { id: "dockerfile", label: "Dockerfile", className: "", min: 120, max: 280, hide: 3 },
  { id: "image", label: "Image", className: "", min: 120, max: 300, hide: 2 },
  { id: "platforms", label: "Platforms", className: "", min: 96, max: 220, hide: 4 },
  { id: "groups", label: "Groups", className: "", min: 80, max: 180, hide: 5 },
  { id: "run", label: "Last run", className: "col-status", min: 96, max: 200, keep: true },
];

function TargetsTable({ def, chosen, inRun, runs, onChange }: { def: BakeDefinition; chosen: Set<string>; inRun: Set<string>; runs: Map<string, TargetRun>; onChange: (next: Set<string>) => void }) {
  const layout = useColumnLayout("bake-targets", TARGET_COLUMNS, [def.targets, runs]);
  const columns = layout.columns;
  return (
    <div ref={layout.ref} style={{ minWidth: 0 }}>
      <TableFrame {...layout.containerProps}>
        <Table
          aria-label="Bake targets"
          className="table bake-table"
          selectionMode="multiple"
          selectionBehavior="toggle"
          selectedKeys={chosen}
          onSelectionChange={(keys) => onChange(keys === "all" ? new Set(def.targets.map((t) => t.name)) : new Set([...keys].map(String)))}
        >
          <TableHeader columns={columns} dependencies={[layout.columnProps]}>
            {(col) =>
              col.id === "check" ? (
                <SortableColumn id="check" {...layout.columnProps("check")} className={col.className}>
                  <SelectCheckbox label="Choose every target" />
                </SortableColumn>
              ) : (
                <SortableColumn id={col.id} {...layout.columnProps(col.id)} className={col.className} isRowHeader={col.id === "name"}>
                  {col.label}
                </SortableColumn>
              )
            }
          </TableHeader>
          <TableBody items={def.targets.map((t) => ({ ...t, id: t.name }))} dependencies={[columns, runs, chosen, inRun]}>
            {(t) => {
              const run = runs.get(t.name);
              const lamp = targetLamp(run);
              return (
                <Row id={t.name} columns={columns} className="react-aria-Row" dependencies={[runs, chosen, inRun]}>
                  {(col) => {
                    switch (col.id) {
                      case "check":
                        return (
                          <Cell className="col-check">
                            <SelectCheckbox label={`Bake ${t.name}`} />
                          </Cell>
                        );
                      case "name":
                        return (
                          <Cell textValue={t.name}>
                            <span className="bake-cell">
                              <span className="mono cell-title truncate" title={t.name} translate="no">
                                {t.name}
                              </span>
                              {t.dependsOn.length > 0 && <span className="subtle truncate">Builds on {t.dependsOn.join(", ")}</span>}
                              {!chosen.has(t.name) && inRun.has(t.name) && <span className="subtle truncate">Built first, for what's chosen</span>}
                              {t.description && (
                                <span className="subtle truncate" title={t.description}>
                                  {t.description}
                                </span>
                              )}
                            </span>
                          </Cell>
                        );
                      case "dockerfile":
                        return (
                          <Cell textValue={dockerfileWords(t, def.folder)}>
                            <span className="mono truncate" title={t.dockerfilePath ?? undefined} translate="no">
                              {dockerfileWords(t, def.folder)}
                              {t.stage && <span className="subtle"> · {t.stage}</span>}
                            </span>
                          </Cell>
                        );
                      case "image":
                        return (
                          <Cell textValue={t.tags.join(", ") || "No tag"}>
                            <span className="mono truncate" title={t.tags.join("\n") || undefined} translate="no">
                              {t.tags[0] ?? <span className="subtle">No tag</span>}
                              {t.tags.length > 1 && <span className="subtle"> +{t.tags.length - 1}</span>}
                            </span>
                          </Cell>
                        );
                      case "platforms":
                        return (
                          <Cell textValue={t.platforms.join(", ") || "The builder's own"}>
                            <span className="mono subtle truncate" translate="no">
                              {t.platforms.length ? t.platforms.join(", ") : "The builder's own"}
                            </span>
                          </Cell>
                        );
                      case "groups":
                        return (
                          <Cell textValue={t.groups.join(", ") || "None"}>
                            <span className="subtle truncate">{t.groups.join(", ") || "None"}</span>
                          </Cell>
                        );
                      default:
                        return (
                          <Cell textValue={lamp?.label ?? "Not run here yet"}>
                            {run && lamp ? (
                              <Link className="cell-link bake-run-link" href={`/builds/${run.build}`} aria-label={`${lamp.label}. View the build of ${t.name}`}>
                                <Lamp spec={lamp} />
                              </Link>
                            ) : (
                              <span className="subtle">Not run here yet</span>
                            )}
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
    </div>
  );
}

function BuilderPicker({ engine, value, onChange, isDisabled }: { engine: EngineKind; value: string; onChange: (v: string) => void; isDisabled?: boolean }) {
  const builders = useQuery({ queryKey: [engine, "builders"], queryFn: () => api.buildxBuilders(engine), staleTime: 30_000, retry: false });
  const current = builders.data?.find((b) => b.current);
  const items = [{ id: "", label: current ? `The one in use (${current.name})` : "The one in use" }, ...(builders.data ?? []).filter((b) => !b.current).map((b) => ({ id: b.name, label: b.name }))];
  return (
    <Select className="bake-builder" aria-label="Builder" selectedKey={value} onSelectionChange={(k: Key | null) => onChange(String(k ?? ""))} isDisabled={isDisabled}>
      <AriaButton className="input select-trigger">
        <SelectValue>{({ selectedText }) => <span className="truncate">Builder: {selectedText}</span>}</SelectValue>
        <ChevronDown size={14} aria-hidden="true" className="subtle" />
      </AriaButton>
      <Popover className="popover" placement="bottom start">
        <ListBox className="menu" items={items}>
          {(item) => (
            <ListBoxItem id={item.id} className="menu-item" textValue={item.label}>
              <span className="menu-item-label">{item.label}</span>
            </ListBoxItem>
          )}
        </ListBox>
      </Popover>
    </Select>
  );
}

function Toggle({ label, isSelected, onChange, isDisabled }: { label: string; isSelected: boolean; onChange: (v: boolean) => void; isDisabled?: boolean }) {
  return (
    <Checkbox className="checkbox" isSelected={isSelected} onChange={onChange} isDisabled={isDisabled}>
      {({ isSelected: on }) => (
        <>
          <span className="checkbox-box" aria-hidden="true">
            {on && <Check size={12} strokeWidth={3} />}
          </span>
          <span>{label}</span>
        </>
      )}
    </Checkbox>
  );
}

/** Choosing what to bake: a group, every target, or nothing for Bake's default. */
function GroupChips({ def, chosen, onChoose }: { def: BakeDefinition; chosen: string[] | null; onChoose: (targets: string[] | null) => void }) {
  const same = (a: string[]) => chosen !== null && a.length === chosen.length && a.every((x) => chosen.includes(x));
  const hasDefault = def.groups.some((g) => g.name === "default");
  return (
    <div className="suggest-row bake-groups" role="group" aria-label="Groups">
      <span className="subtle">Groups</span>
      {hasDefault && (
        <AriaButton className="suggest-chip mono" aria-pressed={chosen === null} onPress={() => onChoose(null)}>
          default <span className="subtle">· {def.defaultTargets.length}</span>
        </AriaButton>
      )}
      {def.groups
        .filter((g) => g.name !== "default")
        .map((g) => (
          <AriaButton
            key={g.name}
            className="suggest-chip mono"
            aria-pressed={same(g.targets)}
            onPress={() => onChoose(g.targets)}
            aria-label={`${g.name} · ${g.targets.length}: ${g.targets.join(", ")}`}
          >
            {g.name} <span className="subtle">· {g.targets.length}</span>
          </AriaButton>
        ))}
      <AriaButton className="suggest-chip" aria-pressed={same(def.targets.map((t) => t.name))} onPress={() => onChoose(def.targets.map((t) => t.name))}>
        Every target
      </AriaButton>
    </div>
  );
}

export function BakePage() {
  const [params, setParams] = useSearchParams();
  const navigate = useNavigate();
  const engine = useActiveKind();
  const { activeInfo } = useEngine();
  const { cancel, notify } = useActivity();
  const startBake = useStartBake();
  const { openBuild } = useUi();
  const focus = useDetailFocus();
  const folder = params.get("folder") ?? "";
  const files = params.getAll("file");
  const filesKey = files.join("\u0000");
  const source: BakeSource | null = useMemo(() => (folder ? { folder, files: filesKey ? filesKey.split("\u0000") : [] } : null), [folder, filesKey]);
  const key = source ? sourceKey(source) : "";
  const unsupported = unsupportedReason(activeInfo, "builds.bake");
  const def = useBakeDefinition(engine, source, !unsupported);
  const run = useBakeRun(key);
  const running = run?.status === "running";
  const tab = params.get("tab") ?? "graph";

  // Targets from the link, or Bake's default group until something is chosen.
  const [chosen, setChosen] = useState<string[] | null>(() => params.get("targets")?.split(",").filter(Boolean) ?? null);
  const [builder, setBuilder] = useState("");
  const [noCache, setNoCache] = useState(false);
  const [pull, setPull] = useState(false);

  useEffect(() => {
    // A definition with nothing to bake isn't worth offering again.
    if (def.data?.targets.length && source) rememberBake(def.data, source.files);
  }, [def.data, source]);

  const d = def.data;
  const chosenSet = useMemo(() => new Set(chosen ?? d?.defaultTargets ?? []), [chosen, d]);
  const asked = d ? askedFor(d, chosen) : [];
  const building = useMemo(() => new Set(d ? runTargets(d, chosen ?? []) : []), [d, chosen]);
  const runs = useMemo(() => new Map((run?.report?.targets ?? []).map((t) => [t.name, t])), [run?.report]);

  const setTab = (k: Key) => setParams((p) => (p.set("tab", String(k)), p), { replace: true });
  const toggle = (name: string) => {
    const next = new Set(chosenSet);
    if (next.has(name)) next.delete(name);
    else next.add(name);
    setChosen([...next]);
  };

  const bake = () => {
    if (!d || !source) return;
    const request: BakeRequest = { source, targets: asked, options: { builder: builder || null, noCache, pull } };
    startBake(engine, request, asked.length === 0 ? "the default group" : words(asked));
  };

  const reveal = () => void revealItemInDir(source?.files[0] ?? d?.files[0] ?? folder).catch((e: Error) => notify({ tone: "danger", title: "Couldn't show the folder", description: e.message }, "failure"));

  if (!source) {
    return (
      <div className="page">
        <EmptyState
          art={<ContainerArt />}
          title="Choose a Bake file"
          actions={
            <>
              <Button icon={FolderOpen} onPress={() => void chooseBake(true, navigate)}>
                Open Folder…
              </Button>
              <Button variant="primary" icon={FileCode} onPress={() => void chooseBake(false, navigate)}>
                Open Bake File…
              </Button>
            </>
          }
        >
          Bake builds every image a docker-bake.hcl, docker-bake.json or Compose file defines, in one run, and each one joins the build history.
        </EmptyState>
      </div>
    );
  }

  const title = `Bake ${baseName(folder)}`;
  const shownFiles = d?.files.length ? d.files : files;
  const primary = running ? (
    <Button icon={Square} onPress={() => run && cancel(run.jobId)}>
      Cancel Bake
    </Button>
  ) : (
    <Button variant="primary" icon={Layers} isDisabled={!!unsupported || !d || chosenSet.size === 0} onPress={bake}>
      {chosen === null ? "Bake Default Group" : asked.length === 1 ? `Bake ${asked[0]}` : `Bake ${pluralize(chosenSet.size, "Target")}`}
    </Button>
  );

  return (
    <div className="page page-detail bake-page" data-focus={focus.expanded || undefined}>
      <div className="detail-crumbs">
        <Breadcrumbs className="breadcrumbs">
          <Breadcrumb>
            <Link href="/builds">Builds</Link>
          </Breadcrumb>
          <Breadcrumb>
            <Link aria-current="page">{title}</Link>
          </Breadcrumb>
        </Breadcrumbs>
      </div>
      <Collapsible collapsed={focus.expanded}>
        <DetailHeader
          title={title}
          status={
            <>
              {running ? (
                <Lamp spec={{ tone: "info", label: `Baking ${pluralize(run?.report?.targets.length ?? building.size, "target")}`, icon: RotateCw, spin: true }} />
              ) : d ? (
                <Lamp spec={{ tone: "ok", label: `${pluralize(d.targets.length, "target")} · ${pluralize(d.groups.length, "group")}`, icon: Layers }} />
              ) : null}
              {shownFiles.map((f) => (
                <MetaItem key={f} title={f}>
                  <span className="mono" translate="no">
                    {baseName(f)}
                  </span>
                </MetaItem>
              ))}
              {d && !running && <MetaItem>Read in {readTime(d.tookMs)}</MetaItem>}
            </>
          }
          actions={
            <>
              <CopyButton value={shownFiles[0] ?? folder} label="Copy the Bake file's path" />
              <IconButton icon={FolderOpen} label="Show in folder" onPress={reveal} />
              <IconButton icon={RotateCw} label="Read the Bake file again" tooltip="Read again" isDisabled={!!unsupported || def.isFetching} onPress={() => void def.refetch()} />
              {primary}
            </>
          }
        />
        {d && !unsupported && (
          <div className="bake-bar">
            <GroupChips def={d} chosen={chosen} onChoose={setChosen} />
            <div className="bake-options">
              <BuilderPicker engine={engine} value={builder} onChange={setBuilder} isDisabled={running} />
              <Toggle label="Don't use the cache" isSelected={noCache} onChange={setNoCache} isDisabled={running} />
              <Toggle label="Pull newer base images" isSelected={pull} onChange={setPull} isDisabled={running} />
            </div>
            <p className="subtle bake-plan" role="status">
              {chosenSet.size === 0
                ? "Choose a target or a group to bake."
                : `Builds ${words([...building])}${building.size > chosenSet.size ? `, with what ${chosenSet.size === 1 ? "it builds" : "they build"} on first` : ""}.`}
            </p>
          </div>
        )}
      </Collapsible>

      {run && run.status !== "running" && <RunBanner run={run} report={run.report} folder={folder} />}
      {d?.notes.map((n) => (
        <Banner key={n} tone="info" icon={Info} title="Only part of the definition is shown" quiet>
          {n}
        </Banner>
      ))}

      {unsupported ? (
        <EmptyState
          art={<Ban size={40} aria-hidden="true" className="subtle" />}
          title={`Bake isn't available on ${engineNames[engine]}`}
          actions={
            <>
              <Button onPress={() => navigate("/settings?section=engines")}>Engines in Settings</Button>
              <Button variant="primary" icon={Hammer} onPress={() => openBuild()}>
                Build an Image…
              </Button>
            </>
          }
        >
          {unsupported}
        </EmptyState>
      ) : def.isPending ? (
        <SkeletonRows rows={5} label="Reading the Bake file" />
      ) : def.error ? (
        <Banner
          tone="danger"
          icon={TriangleExclamationPoint}
          title={`Bake couldn't read ${shownFiles.map(baseName).join(", ") || baseName(folder)}`}
          actions={
            <Button size="sm" icon={RotateCw} onPress={() => void def.refetch()}>
              Read Again
            </Button>
          }
        >
          {def.error.message}
          {(def.error as { detail?: string | null }).detail && <pre className="detail-block bake-error">{(def.error as { detail?: string | null }).detail}</pre>}
        </Banner>
      ) : d && d.targets.length === 0 ? (
        <EmptyState art={<ContainerArt />} title="No targets here">
          {shownFiles.map(baseName).join(", ")} defines no targets for Bake to build. A docker-bake.hcl needs a target block; a Compose file needs a service with build.
        </EmptyState>
      ) : d ? (
        <Tabs className="tabs" selectedKey={tab} onSelectionChange={setTab}>
          <div className="tabs-bar">
            <TabList className="tab-list" aria-label="Bake views">
              <Tab id="graph" className="tab">
                Graph
              </Tab>
              <Tab id="targets" className="tab">
                Targets ({d.targets.length})
              </Tab>
              <Tab id="variables" className="tab">
                Variables{d.variables.length ? ` (${d.variables.length})` : ""}
              </Tab>
            </TabList>
            <FocusToggle expanded={focus.expanded} onToggle={focus.toggle} />
          </div>
          <TabPanel id="graph" className="tab-panel">
            <BakeGraph def={d} chosen={chosenSet} inRun={building} runs={runs} onToggle={toggle} onOnly={(n) => setChosen([n])} />
          </TabPanel>
          <TabPanel id="targets" className="tab-panel">
            <TargetsTable def={d} chosen={chosenSet} inRun={building} runs={runs} onChange={(next) => setChosen([...next])} />
            {running && run?.report && (
              <ul className="bake-progress" aria-label="Progress by target">
                {run.report.targets.map((t) => (
                  <li key={t.name} className="bake-progress-row">
                    <span className="mono" translate="no">
                      {t.name}
                    </span>
                    <StepTrack progress={t.progress} status={t.status} />
                  </li>
                ))}
              </ul>
            )}
          </TabPanel>
          <TabPanel id="variables" className="tab-panel">
            {d.variables.length === 0 ? (
              <EmptyState title="No variables">The definition sets no variables.</EmptyState>
            ) : (
              <>
                <p className="subtle bake-vars-note">
                  Values as Bake reads them now. Set one with an environment variable of the same name, or <span className="mono">--var</span> on the command line.
                </p>
                <ul className="storage-rows bake-vars" aria-label="Bake variables">
                  {d.variables.map((v) => (
                    <li key={v.name} className="storage-row">
                      <span className="storage-row-text">
                        <span className="storage-row-title mono" translate="no">
                          {v.name}
                        </span>
                        {v.description && <span className="subtle">{v.description}</span>}
                      </span>
                      <span className="mono bake-var-value truncate" title={v.value ?? undefined} translate="no">
                        {v.value ?? <span className="subtle">Not set</span>}
                      </span>
                    </li>
                  ))}
                </ul>
              </>
            )}
          </TabPanel>
        </Tabs>
      ) : null}
    </div>
  );
}
