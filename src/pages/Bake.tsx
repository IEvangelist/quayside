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
import { T, useT, type Translate } from "../lib/i18n";
import { SelectCheckbox, SortableColumn, TableFrame } from "../lib/list";
import { formatList } from "../lib/lists";
import { useUi } from "../lib/ui";

/** "Read in 0.8 s", "Read in 120 ms". */
const readTime = (ms: number) => (ms < 1000 ? `${ms} ms` : `${(ms / 1000).toFixed(1)} s`);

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
  const t = useT();
  const navigate = useNavigate();
  if (run.status === "running" || !report) return null;
  const built = report.targets.filter((target) => target.status === "succeeded");
  const failed = report.targets.filter((target) => target.status === "failed");
  const steps = report.targets.reduce((sum, target) => sum + trackWords(target.progress).total, 0);
  const cached = report.targets.reduce((sum, target) => sum + trackWords(target.progress).cached, 0);
  if (run.status === "succeeded") {
    return (
      <Banner
        tone="ok"
        icon={CircleCheck}
        title={t("bake.runBanner.baked", "Baked {{targets}}", { targets: formatList(built.map((target) => target.name)) })}
        actions={
          <Button size="sm" icon={Hammer} onPress={() => navigate("/builds")}>
            {t("bake.runBanner.viewBuilds", "View Builds")}
          </Button>
        }
      >
        {steps > 0 && t("bake.runBanner.cached", { one: "{{cached}} of {{count}} step came from the cache.", other: "{{cached}} of {{count}} steps came from the cache." }, { cached, count: steps })}{" "}
        {t("bake.runBanner.inHistory", "Each target is in the build history with its steps and log.")}
      </Banner>
    );
  }
  if (run.status === "cancelled") {
    return (
      <Banner tone="info" icon={CircleSlash} title={t("bake.runBanner.bakeWasStopped", "The bake was stopped")}>
        {t("bake.runBanner.targetsFinishedFirstKept", "Targets that finished first kept their images. Each target's build in the history says how far it got.")}
      </Banner>
    );
  }
  const first = failed[0];
  const why = first?.progress.error ?? report.error ?? run.error?.message ?? "";
  return (
    <Banner
      tone="danger"
      icon={CircleX}
      title={first ? t("bake.runBanner.targetFailed", "{{name}} failed", { name: first.name }) : t("bake.runBanner.bakeCouldntBuild", "Bake couldn't build {{folder}}", { folder: baseName(folder) })}
      actions={
        first && (
          <Button size="sm" icon={Hammer} onPress={() => navigate(`/builds/${first.build}`)}>
            {t("bake.runBanner.viewBuild", "View the Build of {{name}}", { name: first.name })}
          </Button>
        )
      }
    >
      {why && !/[.!?]$/.test(why) ? `${why}.` : why}
      {built.length > 0 && <> {t("bake.runBanner.builtBeforeFailed", "{{targets}} built before it failed.", { targets: formatList(built.map((target) => target.name)) })}</>}
    </Banner>
  );
}

const TARGET_COLUMNS: (ColumnSpec & { className: string })[] = [
  { id: "check", className: "col-check", fixed: true },
  { id: "name", className: "", min: 140, max: 320, grow: 1 },
  { id: "dockerfile", className: "", min: 120, max: 280, hide: 3 },
  { id: "image", className: "", min: 120, max: 300, hide: 2 },
  { id: "platforms", className: "", min: 96, max: 220, hide: 4 },
  { id: "groups", className: "", min: 80, max: 180, hide: 5 },
  { id: "run", className: "col-status", min: 96, max: 200, keep: true },
];

/** The targets table's headers; the check column shows its checkbox instead. */
const targetColumnLabels = (t: Translate): Record<string, string> => ({
  name: t("bake.column.target", "Target"),
  dockerfile: "Dockerfile", // i18n-ignore: a file's name
  image: t("bake.column.image", "Image"),
  platforms: t("bake.column.platforms", "Platforms"),
  groups: t("bake.column.groups", "Groups"),
  run: t("bake.column.lastRun", "Last run"),
});

function TargetsTable({ def, chosen, inRun, runs, onChange }: { def: BakeDefinition; chosen: Set<string>; inRun: Set<string>; runs: Map<string, TargetRun>; onChange: (next: Set<string>) => void }) {
  const t = useT();
  const labels = useMemo(() => targetColumnLabels(t), [t]);
  const measured = useMemo(() => [def.targets, runs], [def.targets, runs]);
  const layout = useColumnLayout("bake-targets", TARGET_COLUMNS, measured);
  const columns = layout.columns;
  // The same objects from render to render, so React Aria keeps the rows it has (docs/performance.md).
  const items = useMemo(() => def.targets.map((target) => ({ ...target, id: target.name })), [def.targets]);
  return (
    <div ref={layout.ref} style={{ minWidth: 0 }}>
      <TableFrame {...layout.containerProps} rows={items.length}>
        <Table
          aria-label={t("bake.targetsTable.bakeTargets", "Bake targets")}
          className="table bake-table"
          selectionMode="multiple"
          selectionBehavior="toggle"
          selectedKeys={chosen}
          onSelectionChange={(keys) => onChange(keys === "all" ? new Set(def.targets.map((target) => target.name)) : new Set([...keys].map(String)))}
        >
          <TableHeader columns={columns} dependencies={[layout.columnProps, labels]}>
            {(col) =>
              col.id === "check" ? (
                <SortableColumn id="check" {...layout.columnProps("check")} className={col.className}>
                  <SelectCheckbox label={t("bake.targetsTable.chooseEveryTarget", "Choose every target")} />
                </SortableColumn>
              ) : (
                <SortableColumn id={col.id} {...layout.columnProps(col.id)} className={col.className} isRowHeader={col.id === "name"}>
                  {labels[col.id]}
                </SortableColumn>
              )
            }
          </TableHeader>
          <TableBody items={items} dependencies={[columns, runs, chosen, inRun, def.folder, t]}>
            {(target) => {
              const run = runs.get(target.name);
              const lamp = targetLamp(run);
              return (
                <Row id={target.name} columns={columns} className="react-aria-Row" dependencies={[runs, chosen, inRun, def.folder, t]}>
                  {(col) => {
                    switch (col.id) {
                      case "check":
                        return (
                          <Cell className="col-check">
                            <SelectCheckbox label={t("bake.targetsTable.bake", "Bake {{name}}", { name: target.name })} />
                          </Cell>
                        );
                      case "name":
                        return (
                          <Cell textValue={target.name}>
                            <span className="bake-cell">
                              <span className="mono cell-title truncate" title={target.name} translate="no">
                                {target.name}
                              </span>
                              {target.dependsOn.length > 0 && <span className="subtle truncate">{t("bake.targetsTable.buildsOn", "Builds on {{targets}}", { targets: target.dependsOn.join(", ") })}</span>}
                              {!chosen.has(target.name) && inRun.has(target.name) && <span className="subtle truncate">{t("bake.targetsTable.builtFirstWhatsChosen", "Built first, for what's chosen")}</span>}
                              {target.description && (
                                <span className="subtle truncate" title={target.description}>
                                  {target.description}
                                </span>
                              )}
                            </span>
                          </Cell>
                        );
                      case "dockerfile":
                        return (
                          <Cell textValue={dockerfileWords(target, def.folder)}>
                            <span className="mono truncate" title={target.dockerfilePath ?? undefined} translate="no">
                              {dockerfileWords(target, def.folder)}
                              {target.stage && <span className="subtle"> · {target.stage}</span>}
                            </span>
                          </Cell>
                        );
                      case "image":
                        return (
                          <Cell textValue={target.tags.join(", ") || t("bake.targetsTable.noTag", "No tag")}>
                            <span className="mono truncate" title={target.tags.join("\n") || undefined} translate="no">
                              {target.tags[0] ?? <span className="subtle">{t("bake.targetsTable.noTag", "No tag")}</span>}
                              {target.tags.length > 1 && <span className="subtle"> +{target.tags.length - 1}</span>}
                            </span>
                          </Cell>
                        );
                      case "platforms":
                        return (
                          <Cell textValue={target.platforms.join(", ") || t("bake.targetsTable.buildersOwn", "The builder's own")}>
                            <span className="mono subtle truncate" translate="no">
                              {target.platforms.length ? target.platforms.join(", ") : t("bake.targetsTable.buildersOwn", "The builder's own")}
                            </span>
                          </Cell>
                        );
                      case "groups":
                        return (
                          <Cell textValue={target.groups.join(", ") || t("bake.targetsTable.none", "None")}>
                            <span className="subtle truncate">{target.groups.join(", ") || t("bake.targetsTable.none", "None")}</span>
                          </Cell>
                        );
                      default:
                        return (
                          <Cell textValue={lamp?.label ?? t("bake.targetsTable.notRunHereYet", "Not run here yet")}>
                            {run && lamp ? (
                              <Link className="cell-link bake-run-link" href={`/builds/${run.build}`} aria-label={t("bake.targetsTable.viewBuild", "{{label}}. View the build of {{name}}", { label: lamp.label, name: target.name })}>
                                <Lamp spec={lamp} />
                              </Link>
                            ) : (
                              <span className="subtle">{t("bake.targetsTable.notRunHereYet", "Not run here yet")}</span>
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
  const t = useT();
  const builders = useQuery({ queryKey: [engine, "builders"], queryFn: () => api.buildxBuilders(engine), staleTime: 30_000, retry: false });
  const current = builders.data?.find((b) => b.current);
  const items = [{ id: "", label: current ? t("bake.builderPicker.inUseNamed", "The one in use ({{name}})", { name: current.name }) : t("bake.builderPicker.inUse", "The one in use") }, ...(builders.data ?? []).filter((b) => !b.current).map((b) => ({ id: b.name, label: b.name }))];
  return (
    <Select className="bake-builder" aria-label={t("bake.builderPicker.builder", "Builder")} selectedKey={value} onSelectionChange={(k: Key | null) => onChange(String(k ?? ""))} isDisabled={isDisabled}>
      <AriaButton className="input select-trigger">
        <SelectValue>{({ selectedText }) => <span className="truncate">{t("bake.builderPicker.selected", "Builder: {{builder}}", { builder: selectedText })}</span>}</SelectValue>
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
  const t = useT();
  const same = (a: string[]) => chosen !== null && a.length === chosen.length && a.every((x) => chosen.includes(x));
  const hasDefault = def.groups.some((g) => g.name === "default");
  return (
    <div className="suggest-row bake-groups" role="group" aria-label={t("bake.groupChips.groups", "Groups")}>
      <span className="subtle">{t("bake.groupChips.groups", "Groups")}</span>
      {hasDefault && (
        <AriaButton className="suggest-chip mono" aria-pressed={chosen === null} onPress={() => onChoose(null)}>
          {/* i18n-ignore: the name Bake gives the group */}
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
      <AriaButton className="suggest-chip" aria-pressed={same(def.targets.map((target) => target.name))} onPress={() => onChoose(def.targets.map((target) => target.name))}>
        {t("bake.groupChips.everyTarget", "Every target")}
      </AriaButton>
    </div>
  );
}

export function BakePage() {
  const t = useT();
  const [params, setParams] = useSearchParams();
  const navigate = useNavigate();
  const engine = useActiveKind();
  const { activeInfo } = useEngine();
  const { cancel, notify } = useActivity();
  const startBake = useStartBake();
  const { openBuild } = useUi();
  const focus = useDetailFocus("graph");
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
  const runs = useMemo(() => new Map((run?.report?.targets ?? []).map((target) => [target.name, target])), [run?.report]);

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
    startBake(engine, request);
  };

  const reveal = () => void revealItemInDir(source?.files[0] ?? d?.files[0] ?? folder).catch((e: Error) => notify({ tone: "danger", title: t("bake.couldntShowFolder", "Couldn't show the folder"), description: e.message }, "failure"));

  if (!source) {
    return (
      <div className="page">
        <EmptyState
          art={<ContainerArt />}
          title={t("bake.chooseBakeFile", "Choose a Bake file")}
          actions={
            <>
              <Button icon={FolderOpen} onPress={() => void chooseBake(true, navigate)}>
                {t("bake.openFolder", "Open Folder…")}
              </Button>
              <Button variant="primary" icon={FileCode} onPress={() => void chooseBake(false, navigate)}>
                {t("bake.openBakeFile", "Open Bake File…")}
              </Button>
            </>
          }
        >
          {t("bake.bakeBuildsEveryImage", "Bake builds every image a docker-bake.hcl, docker-bake.json or Compose file defines, in one run, and each one joins the build history.")}
        </EmptyState>
      </div>
    );
  }

  const title = t("bake.pageTitle", "Bake {{folder}}", { folder: baseName(folder) });
  const shownFiles = d?.files.length ? d.files : files;
  const primary = running ? (
    <Button icon={Square} onPress={() => run && cancel(run.jobId)}>
      {t("bake.cancelBake", "Cancel Bake")}
    </Button>
  ) : (
    <Button variant="primary" icon={Layers} isDisabled={!!unsupported || !d || chosenSet.size === 0} onPress={bake}>
      {chosen === null ? t("bake.bakeDefaultGroup", "Bake Default Group") : asked.length === 1 ? t("bake.bakeOne", "Bake {{target}}", { target: asked[0] }) : t("bake.bakeTargets", { one: "Bake {{count}} Target", other: "Bake {{count}} Targets" }, { count: chosenSet.size })}
    </Button>
  );

  return (
    <div className="page page-detail bake-page" data-focus={focus.expanded || undefined}>
      <div className="detail-crumbs">
        <Breadcrumbs className="breadcrumbs">
          <Breadcrumb>
            <Link href="/builds">{t("bake.crumbBuilds", "Builds")}</Link>
          </Breadcrumb>
          <Breadcrumb>
            <Link aria-current="page">{title}</Link>
          </Breadcrumb>
        </Breadcrumbs>
      </div>
      <Collapsible collapsed={focus.expanded}>
        <DetailHeader
          title={title}
          subject={baseName(folder)}
          status={
            <>
              {running ? (
                <Lamp spec={{ tone: "info", label: t("bake.baking", { one: "Baking {{count}} target", other: "Baking {{count}} targets" }, { count: run?.report?.targets.length ?? building.size }), icon: RotateCw, spin: true }} />
              ) : d ? (
                <Lamp spec={{ tone: "ok", label: `${t("bake.targetCount", { one: "{{count}} target", other: "{{count}} targets" }, { count: d.targets.length })} · ${t("bake.groupCount", { one: "{{count}} group", other: "{{count}} groups" }, { count: d.groups.length })}`, icon: Layers }} />
              ) : null}
              {shownFiles.map((f) => (
                <MetaItem key={f} title={f}>
                  <span className="mono" translate="no">
                    {baseName(f)}
                  </span>
                </MetaItem>
              ))}
              {d && !running && <MetaItem>{t("bake.readIn", "Read in {{time}}", { time: readTime(d.tookMs) })}</MetaItem>}
            </>
          }
          actions={
            <>
              <CopyButton value={shownFiles[0] ?? folder} label={t("bake.copyBakeFilesPath", "Copy the Bake file's path")} />
              <IconButton icon={FolderOpen} label={t("bake.showFolder", "Show in folder")} onPress={reveal} />
              <IconButton icon={RotateCw} label={t("bake.readBakeFileAgain", "Read the Bake file again")} tooltip={t("bake.readAgain", "Read again")} isDisabled={!!unsupported || def.isFetching} onPress={() => void def.refetch()} />
              {primary}
            </>
          }
        />
        {d && !unsupported && (
          <div className="bake-bar">
            <GroupChips def={d} chosen={chosen} onChoose={setChosen} />
            <div className="bake-options">
              <BuilderPicker engine={engine} value={builder} onChange={setBuilder} isDisabled={running} />
              <Toggle label={t("bake.dontUseCache", "Don't use the cache")} isSelected={noCache} onChange={setNoCache} isDisabled={running} />
              <Toggle label={t("bake.pullNewerBaseImages", "Pull newer base images")} isSelected={pull} onChange={setPull} isDisabled={running} />
            </div>
            <p className="subtle bake-plan" role="status">
              {chosenSet.size === 0
                ? t("bake.chooseTargetGroupBake", "Choose a target or a group to bake.")
                : building.size > chosenSet.size
                  ? chosenSet.size === 1
                    ? t("bake.plan.withItsBase", "Builds {{targets}}, with what it builds on first.", { targets: formatList([...building]) })
                    : t("bake.plan.withTheirBase", "Builds {{targets}}, with what they build on first.", { targets: formatList([...building]) })
                  : t("bake.plan.builds", "Builds {{targets}}.", { targets: formatList([...building]) })}
            </p>
          </div>
        )}
      </Collapsible>

      {run && run.status !== "running" && <RunBanner run={run} report={run.report} folder={folder} />}
      {d?.notes.map((n) => (
        <Banner key={n} tone="info" icon={Info} title={t("bake.onlyPartDefinitionShown", "Only part of the definition is shown")} quiet>
          {n}
        </Banner>
      ))}

      {unsupported ? (
        <EmptyState
          art={<Ban size={40} aria-hidden="true" className="subtle" />}
          title={t("bake.unavailable", "Bake isn't available on {{engine}}", { engine: engineNames[engine] })}
          actions={
            <>
              <Button onPress={() => navigate("/settings?section=engines")}>{t("bake.enginesSettings", "Engines in Settings")}</Button>
              <Button variant="primary" icon={Hammer} onPress={() => openBuild()}>
                {t("bake.buildImage", "Build an Image…")}
              </Button>
            </>
          }
        >
          {unsupported}
        </EmptyState>
      ) : def.isPending ? (
        <SkeletonRows rows={5} label={t("bake.readingBakeFile", "Reading the Bake file")} />
      ) : def.error ? (
        <Banner
          tone="danger"
          icon={TriangleExclamationPoint}
          title={t("bake.couldntRead", "Bake couldn't read {{files}}", { files: shownFiles.map(baseName).join(", ") || baseName(folder) })}
          actions={
            <Button size="sm" icon={RotateCw} onPress={() => void def.refetch()}>
              {t("bake.readAgainButton", "Read Again")}
            </Button>
          }
        >
          {def.error.message}
          {(def.error as { detail?: string | null }).detail && <pre className="detail-block bake-error">{(def.error as { detail?: string | null }).detail}</pre>}
        </Banner>
      ) : d && d.targets.length === 0 ? (
        <EmptyState art={<ContainerArt />} title={t("bake.noTargetsHere", "No targets here")}>
          {t("bake.noTargetsBody", "{{files}} defines no targets for Bake to build. A docker-bake.hcl needs a target block; a Compose file needs a service with build.", { files: shownFiles.map(baseName).join(", ") })}
        </EmptyState>
      ) : d ? (
        <Tabs className="tabs" selectedKey={tab} onSelectionChange={setTab}>
          <div className="tabs-bar">
            <TabList className="tab-list" aria-label={t("bake.bakeViews", "Bake views")}>
              <Tab id="graph" className="tab">
                {t("bake.tab.graph", "Graph")}
              </Tab>
              <Tab id="targets" className="tab">
                {t("bake.tab.targets", "Targets ({{count}})", { count: d.targets.length })}
              </Tab>
              <Tab id="variables" className="tab">
                {d.variables.length ? t("bake.tab.variablesCount", "Variables ({{count}})", { count: d.variables.length }) : t("bake.tab.variables", "Variables")}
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
              <ul className="bake-progress" aria-label={t("bake.progressTarget", "Progress by target")}>
                {run.report.targets.map((target) => (
                  <li key={target.name} className="bake-progress-row">
                    <span className="mono" translate="no">
                      {target.name}
                    </span>
                    <StepTrack progress={target.progress} status={target.status} />
                  </li>
                ))}
              </ul>
            )}
          </TabPanel>
          <TabPanel id="variables" className="tab-panel">
            {d.variables.length === 0 ? (
              <EmptyState title={t("bake.noVariables", "No variables")}>{t("bake.definitionSetsNoVariables", "The definition sets no variables.")}</EmptyState>
            ) : (
              <>
                <p className="subtle bake-vars-note">
                  <T
                    id="bake.variablesNote"
                    message="Values as Bake reads them now. Set one with an environment variable of the same name, or {{flag}} on the command line."
                    values={{
                      // i18n-ignore: a command line flag
                      flag: <span className="mono">--var</span>,
                    }}
                  />
                </p>
                <ul className="storage-rows bake-vars" aria-label={t("bake.bakeVariables", "Bake variables")}>
                  {d.variables.map((v) => (
                    <li key={v.name} className="storage-row">
                      <span className="storage-row-text">
                        <span className="storage-row-title mono" translate="no">
                          {v.name}
                        </span>
                        {v.description && <span className="subtle">{v.description}</span>}
                      </span>
                      <span className="mono bake-var-value truncate" title={v.value ?? undefined} translate="no">
                        {v.value ?? <span className="subtle">{t("bake.notSet", "Not set")}</span>}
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
