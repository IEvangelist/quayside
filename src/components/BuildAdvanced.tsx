import { open } from "@tauri-apps/plugin-dialog";
import { useQuery } from "@tanstack/react-query";
import { Ban, Check, ChevronDown, ChevronRight, Folder, Plus, X } from "lucide-react";
import { useId } from "react";
import { Button as AriaButton, Checkbox, Input, ListBox, ListBoxItem, Popover, Select, SelectValue, ToggleButton, ToggleButtonGroup, type Key } from "react-aria-components";
import { api, type BuildSpec, type CacheOption, type EngineInfo } from "../lib/api";
import { cacheProblem, unsupportedReason } from "../lib/buildkit";
import { T, t, useT } from "../lib/i18n";
import { Button, IconButton } from "./ui";

type Stored = "local" | "registry";
type Saved = "none" | Stored | "inline";

export interface CacheRow {
  id: number;
  kind: Stored;
  location: string;
}

/** The Build dialog's Advanced choices: the builder, where to read a cache and where to save one. */
export interface Advanced {
  builder: string;
  from: CacheRow[];
  to: { kind: Saved; location: string; allStages: boolean };
}

let nextRow = 1;

export const emptyAdvanced = (): Advanced => ({ builder: "", from: [], to: { kind: "none", location: "", allStages: false } });

/** An earlier build's Advanced choices, to edit and run again. */
export function advancedOf(spec: BuildSpec | undefined): Advanced {
  if (!spec) return emptyAdvanced();
  return {
    builder: spec.builder ?? "",
    from: (spec.cacheFrom ?? []).filter((c) => c.kind !== "inline").map((c) => ({ id: nextRow++, kind: c.kind as Stored, location: c.location })),
    to: spec.cacheTo ? { kind: spec.cacheTo.kind, location: spec.cacheTo.location, allStages: spec.cacheTo.allStages } : { kind: "none", location: "", allStages: false },
  };
}

/** Whether anything in Advanced differs from building as usual. */
export const advancedUsed = (a: Advanced) => !!a.builder || a.from.length > 0 || a.to.kind !== "none";

/** What a cache kind is called in the dialog. */
function kindLabel(kind: Saved): string {
  switch (kind) {
    case "none":
      return t("buildAdvanced.kind.none", "Don't save");
    case "local":
      return t("buildAdvanced.kind.local", "Folder");
    case "registry":
      return t("buildAdvanced.kind.registry", "Registry");
    case "inline":
      return t("buildAdvanced.kind.inline", "Inside the image");
  }
}

/** Why each cache kind isn't here on this engine, grouped when kinds share a reason. */
function unavailable(info: EngineInfo | undefined, kinds: (Stored | "inline")[]) {
  const why = new Map<string, string[]>();
  for (const k of kinds) {
    const reason = unsupportedReason(info, `builds.cache.${k}`);
    if (reason) why.set(reason, [...(why.get(reason) ?? []), kindLabel(k)]);
  }
  return why;
}

/** Problems in Advanced that stop a build, by where they show. */
export function advancedProblems(a: Advanced, info: EngineInfo | undefined): { from: Record<number, string>; to: string | null; any: boolean } {
  const check = (kind: Stored | "inline", location: string) => unsupportedReason(info, `builds.cache.${kind}`) ?? cacheProblem({ kind, location }) ?? podmanProblem(info, kind, location);
  const from: Record<number, string> = {};
  for (const row of a.from) {
    const problem = check(row.kind, row.location);
    if (problem) from[row.id] = problem;
  }
  const to = a.to.kind === "none" ? null : check(a.to.kind, a.to.location);
  return { from, to, any: !!to || Object.keys(from).length > 0 };
}

/** Buildah takes a repository for its cache and tags each step in it itself. Mirrors `podman_cache_repository`. */
function podmanProblem(info: EngineInfo | undefined, kind: Stored | "inline", location: string) {
  if (info?.kind !== "podman" || kind !== "registry") return null;
  const r = location.trim();
  const last = r.split("/").pop() ?? r;
  return r.includes("@") || (r.includes("/") && last.includes(":")) ? t("buildAdvanced.podmanTagged", "Podman takes a repository without a tag, such as quay.io/you/app-cache.") : null;
}

/** The spec's builder and cache fields for Advanced's choices. */
export function advancedSpec(a: Advanced, info: EngineInfo | undefined): Pick<BuildSpec, "builder" | "cacheFrom" | "cacheTo"> {
  const builders = !unsupportedReason(info, "builds.builders");
  const podman = info?.kind === "podman";
  return {
    builder: (builders && a.builder.trim()) || undefined,
    cacheFrom: a.from.length ? a.from.map((r): CacheOption => ({ kind: r.kind, location: r.location.trim(), allStages: false })) : undefined,
    cacheTo: a.to.kind === "none" ? undefined : { kind: a.to.kind, location: a.to.kind === "inline" ? "" : a.to.location.trim(), allStages: a.to.kind !== "inline" && !podman && a.to.allStages },
  };
}

/** "builder multiarch, a cache from 1 place, saving to a folder", for the folded summary. */
export function advancedSummary(a: Advanced): string {
  const builder = a.builder;
  const count = a.from.length;
  const to = a.to.kind;
  if (to === "none") {
    if (count === 0) return builder ? t("buildAdvanced.summary.builder", "Builder {{builder}}", { builder }) : t("buildAdvanced.summary.empty", "Builder and build cache");
    return builder
      ? t("buildAdvanced.summary.builderReads", { one: "Builder {{builder}} and reads a cache from {{count}} place", other: "Builder {{builder}} and reads a cache from {{count}} places" }, { builder, count })
      : t("buildAdvanced.summary.reads", { one: "Reads a cache from {{count}} place", other: "Reads a cache from {{count}} places" }, { count });
  }
  if (count === 0) {
    return builder
      ? t(
          "buildAdvanced.summary.builderSaves",
          { inline: "Builder {{builder}} and saves its cache inside the image", local: "Builder {{builder}} and saves its cache to a folder", other: "Builder {{builder}} and saves its cache to a registry" },
          { builder, select: to },
        )
      : t("buildAdvanced.summary.saves", { inline: "Saves its cache inside the image", local: "Saves its cache to a folder", other: "Saves its cache to a registry" }, { select: to });
  }
  if (builder) {
    if (to === "inline")
      return t(
        "buildAdvanced.summary.builderReadsSaves.inline",
        { one: "Builder {{builder}}, reads a cache from {{count}} place and saves its cache inside the image", other: "Builder {{builder}}, reads a cache from {{count}} places and saves its cache inside the image" },
        { builder, count },
      );
    if (to === "local")
      return t(
        "buildAdvanced.summary.builderReadsSaves.local",
        { one: "Builder {{builder}}, reads a cache from {{count}} place and saves its cache to a folder", other: "Builder {{builder}}, reads a cache from {{count}} places and saves its cache to a folder" },
        { builder, count },
      );
    return t(
      "buildAdvanced.summary.builderReadsSaves.registry",
      { one: "Builder {{builder}}, reads a cache from {{count}} place and saves its cache to a registry", other: "Builder {{builder}}, reads a cache from {{count}} places and saves its cache to a registry" },
      { builder, count },
    );
  }
  if (to === "inline")
    return t("buildAdvanced.summary.readsSaves.inline", { one: "Reads a cache from {{count}} place and saves its cache inside the image", other: "Reads a cache from {{count}} places and saves its cache inside the image" }, { count });
  if (to === "local")
    return t("buildAdvanced.summary.readsSaves.local", { one: "Reads a cache from {{count}} place and saves its cache to a folder", other: "Reads a cache from {{count}} places and saves its cache to a folder" }, { count });
  return t("buildAdvanced.summary.readsSaves.registry", { one: "Reads a cache from {{count}} place and saves its cache to a registry", other: "Reads a cache from {{count}} places and saves its cache to a registry" }, { count });
}

function Why({ why }: { why: Map<string, string[]> }) {
  const t = useT();
  if (why.size === 0) return null;
  return (
    <div className="netc-whys">
      {[...why].map(([reason, labels]) => (
        <p key={reason} className="netc-why">
          <Ban size={14} aria-hidden="true" />
          <span>
            {labels.length < 2
              ? t("buildAdvanced.why.single", "{{kind}}: {{reason}}", { kind: labels[0] ?? "", reason })
              : t("buildAdvanced.why.several", "{{kinds}} and {{last}}: {{reason}}", { kinds: labels.slice(0, -1).join(", "), last: labels[labels.length - 1], reason })}
          </span>
        </p>
      ))}
    </div>
  );
}

const placeholder = (kind: Stored, podman: boolean) => (kind === "local" ? "C:\\cache\\app…" : podman ? "quay.io/you/app-cache…" : "registry.example.com/team/app-cache:latest…");

/**
 * Advanced, folded under the Build dialog's main fields: which builder builds, where cached steps
 * come from, and where the build saves its cache. Each choice the engine can't make stays in view,
 * disabled, with the reason under it.
 */
export function BuildAdvanced({
  value,
  onChange,
  info,
  submitted,
  isOpen,
  onOpenChange,
}: {
  value: Advanced;
  onChange: (next: Advanced) => void;
  info: EngineInfo | undefined;
  submitted: boolean;
  isOpen: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const panelId = useId();
  const t = useT();
  const engine = info?.kind;
  const buildersWhy = unsupportedReason(info, "builds.builders");
  const builders = useQuery({ queryKey: [engine, "builders"], queryFn: () => api.buildxBuilders(engine!), enabled: isOpen && !!engine && !buildersWhy, staleTime: 30_000, retry: false });
  const problems = advancedProblems(value, info);
  const stored: Stored[] = ["local", "registry"];
  const readable = stored.filter((k) => !unsupportedReason(info, `builds.cache.${k}`));
  const fromWhy = unavailable(info, stored);
  const toWhy = unavailable(info, ["local", "registry", "inline"]);
  const podman = engine === "podman";
  const current = builders.data?.find((b) => b.current);
  const set = (patch: Partial<Advanced>) => onChange({ ...value, ...patch });
  const setTo = (patch: Partial<Advanced["to"]>) => set({ to: { ...value.to, ...patch } });
  const setRow = (id: number, patch: Partial<CacheRow>) => set({ from: value.from.map((r) => (r.id === id ? { ...r, ...patch } : r)) });
  const browse = async (title: string) => {
    const picked = await open({ directory: true, title });
    return typeof picked === "string" ? picked : null;
  };
  const builderItems = [
    { id: "", label: current ? t("buildAdvanced.builder.inUseNamed", "The one in use ({{name}})", { name: current.name }) : t("buildAdvanced.builder.inUse", "The one in use") },
    ...(builders.data ?? []).filter((b) => !b.current).map((b) => ({ id: b.name, label: b.name })),
  ];
  if (value.builder && !builderItems.some((i) => i.id === value.builder)) builderItems.push({ id: value.builder, label: value.builder });

  return (
    <div className="build-advanced">
      <AriaButton className="netc-disclosure build-advanced-toggle" aria-expanded={isOpen} aria-controls={isOpen ? panelId : undefined} onPress={() => onOpenChange(!isOpen)}>
        <ChevronRight size={14} className="netc-chevron" aria-hidden="true" />
        <span className="build-advanced-label">{t("buildAdvanced.toggle", "Advanced")}</span>
        <span className="subtle truncate">{advancedSummary(value)}</span>
      </AriaButton>
      {isOpen && (
        <div id={panelId} className="build-advanced-panel">
          <div className="field">
            <span className="field-label" id={`${panelId}-builder`}>
              {t("buildAdvanced.builder.label", "Builder")}
            </span>
            <Select
              className="build-builder"
              aria-labelledby={`${panelId}-builder`}
              isDisabled={!!buildersWhy}
              selectedKey={value.builder}
              onSelectionChange={(k: Key | null) => set({ builder: k ? String(k) : "" })}
            >
              <AriaButton className="input select-trigger">
                <SelectValue className="truncate mono" />
                <ChevronDown size={14} aria-hidden="true" className="subtle" />
              </AriaButton>
              <Popover className="popover" placement="bottom start">
                <ListBox className="menu" items={builderItems}>
                  {(item) => (
                    <ListBoxItem id={item.id} className="menu-item" textValue={item.label}>
                      <span className="menu-item-label mono">{item.label}</span>
                    </ListBoxItem>
                  )}
                </ListBox>
              </Popover>
            </Select>
            <p className="field-description">
              {buildersWhy ??
                (builders.error
                  ? t("buildAdvanced.builder.listFailed", "Couldn't list builders: {{message}}", { message: builders.error.message })
                  : t("buildAdvanced.builder.hint", "A builder other than the engine's own keeps what it builds to itself; Quayside loads the image into the engine afterwards."))}
            </p>
          </div>

          <fieldset className="run-section">
            <legend className="field-label">{t("buildAdvanced.from.legend", "Read a cache from")}</legend>
            {value.from.map((row) => (
              <div key={row.id} className="run-row-wrap">
                <div className="run-row build-cache-row">
                  <ToggleButtonGroup
                    className="segmented"
                    aria-label={t("buildAdvanced.from.kind", "Where the cache is")}
                    selectionMode="single"
                    disallowEmptySelection
                    selectedKeys={[row.kind]}
                    onSelectionChange={(keys) => {
                      const next = [...keys][0];
                      if (next) setRow(row.id, { kind: String(next) as Stored, location: "" });
                    }}
                  >
                    {stored.map((k) => (
                      <ToggleButton key={k} id={k} className="segment" isDisabled={!readable.includes(k)}>
                        {kindLabel(k)}
                      </ToggleButton>
                    ))}
                  </ToggleButtonGroup>
                  <Input
                    className="input mono"
                    aria-label={row.kind === "local" ? t("buildAdvanced.from.folder", "Cache folder") : t("buildAdvanced.from.reference", "Cache image reference")}
                    placeholder={placeholder(row.kind, podman)}
                    value={row.location}
                    onChange={(e) => setRow(row.id, { location: e.target.value })}
                    spellCheck={false}
                    autoComplete="off"
                    aria-invalid={(submitted && !!problems.from[row.id]) || undefined}
                  />
                  {row.kind === "local" && (
                    <Button size="sm" icon={Folder} onPress={() => void browse(t("buildAdvanced.from.browseTitle", "Choose the cache folder")).then((p) => p && setRow(row.id, { location: p }))}>
                      {t("buildAdvanced.browse", "Browse…")}
                    </Button>
                  )}
                  <IconButton size="sm" label={t("buildAdvanced.from.remove", "Remove cache source")} icon={X} onPress={() => set({ from: value.from.filter((r) => r.id !== row.id) })} />
                </div>
                {submitted && problems.from[row.id] && <p className="field-error">{problems.from[row.id]}</p>}
              </div>
            ))}
            <div className="suggest-row">
              <Button
                size="sm"
                variant="quiet"
                icon={Plus}
                isDisabled={readable.length === 0}
                onPress={() => set({ from: [...value.from, { id: nextRow++, kind: readable[0] ?? "local", location: value.to.kind === readable[0] ? value.to.location : "" }] })}
              >
                {t("buildAdvanced.from.add", "Add Cache Source")}
              </Button>
              {readable.length > 0 && <span className="subtle">{t("buildAdvanced.from.hint", "Steps found there are reused instead of run again; a missing cache only means a slower build.")}</span>}
            </div>
            <Why why={fromWhy} />
          </fieldset>

          <fieldset className="run-section">
            <legend className="field-label">{t("buildAdvanced.to.legend", "Save the cache to")}</legend>
            <ToggleButtonGroup
              className="segmented"
              aria-label={t("buildAdvanced.to.legend", "Save the cache to")}
              selectionMode="single"
              disallowEmptySelection
              selectedKeys={[value.to.kind]}
              onSelectionChange={(keys) => {
                const next = [...keys][0];
                if (next) setTo({ kind: String(next) as Saved, location: "" });
              }}
            >
              {(["none", "local", "registry", "inline"] as Saved[]).map((k) => (
                <ToggleButton key={k} id={k} className="segment" isDisabled={k !== "none" && !!unsupportedReason(info, `builds.cache.${k}`)}>
                  {kindLabel(k)}
                </ToggleButton>
              ))}
            </ToggleButtonGroup>
            {(value.to.kind === "local" || value.to.kind === "registry") && (
              <>
                <div className="run-row run-row-picker">
                  <Input
                    className="input mono"
                    aria-label={value.to.kind === "local" ? t("buildAdvanced.to.folder", "Folder to save the cache in") : t("buildAdvanced.to.reference", "Image reference to push the cache to")}
                    placeholder={placeholder(value.to.kind, podman)}
                    value={value.to.location}
                    onChange={(e) => setTo({ location: e.target.value })}
                    spellCheck={false}
                    autoComplete="off"
                    aria-invalid={(submitted && !!problems.to) || undefined}
                  />
                  {value.to.kind === "local" && (
                    <Button icon={Folder} onPress={() => void browse(t("buildAdvanced.to.browseTitle", "Choose a folder for the cache")).then((p) => p && setTo({ location: p }))}>
                      {t("buildAdvanced.browse", "Browse…")}
                    </Button>
                  )}
                </div>
                {submitted && problems.to && <p className="field-error">{problems.to}</p>}
                {podman ? (
                  <p className="field-description">{t("buildAdvanced.to.podman", "Podman pushes each cached step to this repository, so give it one without a tag.")}</p>
                ) : (
                  <Checkbox className="checkbox" name="build-cache-all-stages" isSelected={value.to.allStages} onChange={(allStages) => setTo({ allStages })}>
                    {({ isSelected: on }) => (
                      <>
                        <span className="checkbox-box" aria-hidden="true">
                          {on && <Check size={12} strokeWidth={3} />}
                        </span>
                        <span>
                          <T
                            id="buildAdvanced.to.allStages"
                            message="Every stage {{#detail}}· caches the steps of earlier stages too (mode=max), so more is reused and the cache is bigger{{/detail}}"
                            values={{ detail: (text) => <span className="subtle">{text}</span> }}
                          />
                        </span>
                      </>
                    )}
                  </Checkbox>
                )}
              </>
            )}
            <p className="field-description">
              {value.to.kind === "inline"
                ? t("buildAdvanced.to.hint.inline", "The cache travels with the image when you push it; later builds read it by adding the image as a registry cache source.")
                : value.to.kind === "none"
                  ? t("buildAdvanced.to.hint.none", "Builds keep their usual cache on the builder. Save one elsewhere to share it with CI or another PC.")
                  : engine === "docker"
                    ? t("buildAdvanced.to.hint.docker", "The engine's own builder saves a cache only with the containerd image store; another builder always can.")
                    : t("buildAdvanced.to.hint.saved", "Saved once the image is built.")}
            </p>
            <Why why={toWhy} />
          </fieldset>
        </div>
      )}
    </div>
  );
}
