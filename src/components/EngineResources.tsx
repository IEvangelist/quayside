import { useQuery } from "@tanstack/react-query";
import { Cpu, HardDrive, MemoryStick, RotateCw, Timer, TriangleExclamationPoint, Undo2 } from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";
import { Label, Slider, SliderOutput, SliderThumb, SliderTrack, Switch } from "react-aria-components";
import { api, supportOf, type EngineKind, type EngineResources, type ResourceField, type ResourceValues } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useEngine } from "../lib/engine";
import { pluralize } from "../lib/format";
import { useContainers } from "../lib/queries";
import { useUi } from "../lib/ui";
import { CopyButton } from "./DetailLayout";
import { Banner, Button } from "./ui";

const GB = 1024 ** 3;

function same(a: ResourceValues, b: ResourceValues) {
  return a.cpus === b.cpus && a.memoryBytes === b.memoryBytes && a.diskBytes === b.diskBytes && a.idleSeconds === b.idleSeconds && a.exposePorts === b.exposePorts && a.rootful === b.rootful;
}

/** Sizes as Windows and WSL write them: binary units labelled GB and TB. */
function sizeLabel(bytes: number) {
  return bytes >= 1024 * GB ? `${Math.round((bytes / (1024 * GB)) * 10) / 10} TB` : `${Math.round(bytes / GB)} GB`;
}

function idleLabel(seconds: number) {
  return seconds < 60 ? pluralize(seconds, "second") : seconds % 60 === 0 ? pluralize(seconds / 60, "minute") : `${Math.round(seconds / 6) / 10} minutes`;
}

/** One numeric resource: a slider with the engine's default as an explicit, resettable state. */
function ResourceSlider({
  icon: Icon,
  label,
  value,
  fallback,
  min,
  max,
  step,
  format,
  defaultLabel,
  onChange,
}: {
  icon: typeof Cpu;
  label: string;
  value: number | null;
  fallback: number;
  min: number;
  max: number;
  step: number;
  format: (v: number) => string;
  defaultLabel: string;
  onChange: (v: number | null) => void;
}) {
  const isDefault = value === null;
  return (
    <div className="resource" data-default={isDefault || undefined}>
      <Slider className="resource-slider" minValue={min} maxValue={max} step={step} value={value ?? fallback} onChange={(v) => onChange(v as number)}>
        <div className="resource-head">
          <Icon size={16} className="subtle" aria-hidden="true" />
          <Label className="resource-label">{label}</Label>
          <SliderOutput className="resource-value num">{() => (isDefault ? defaultLabel : format(value))}</SliderOutput>
          {!isDefault && (
            <Button size="sm" variant="quiet" icon={Undo2} onPress={() => onChange(null)}>
              Use Default
            </Button>
          )}
        </div>
        <SliderTrack className="slider-track">
          {({ state }) => (
            <>
              <span className="slider-fill" style={{ inlineSize: `${state.getThumbPercent(0) * 100}%` }} />
              <SliderThumb className="slider-thumb" />
            </>
          )}
        </SliderTrack>
        <span className="resource-scale num" aria-hidden="true">
          <span>{format(min)}</span>
          <span>{format(max)}</span>
        </span>
      </Slider>
    </div>
  );
}

/** Confirms, restarts the active engine, reconnects, and reports the outcome. */
export function useRestartEngine() {
  const { restart, activeInfo } = useEngine();
  const { notify } = useActivity();
  const { confirm } = useUi();
  const containers = useContainers();
  const name = activeInfo?.displayName ?? "the engine";
  return async ({ title, doneDetail }: { title?: string; doneDetail?: string } = {}) => {
    const running = (containers.data ?? []).filter((c) => c.state === "running").length;
    const ok = await confirm({
      title: title ?? `Restart ${name}?`,
      body: running
        ? `${pluralize(running, "running container")} will stop. Containers with a restart policy start again on their own; others stay stopped until you start them.`
        : "Nothing is running, so nothing is interrupted.",
      confirmLabel: "Restart Engine",
    });
    if (!ok) return false;
    try {
      await restart();
      notify({ tone: "ok", title: `${name} restarted`, description: doneDetail }, "success");
      return true;
    } catch (e) {
      notify({ tone: "danger", title: `Couldn't restart ${name}`, description: (e as Error).message }, "failure");
      return false;
    }
  };
}

/**
 * CPU, memory, disk and idle settings for engines Quayside can size (WSL Containers' session, a
 * Podman machine), applied with a restart. Engines sized elsewhere explain where.
 */
export function EngineResourcesPanel({ engine, engineName }: { engine: EngineKind; engineName: string }) {
  const { notify } = useActivity();
  const { restarting, activeInfo } = useEngine();
  // An engine on another computer restarts there, not from here.
  const canRestart = supportOf(activeInfo, "engine.restart")?.support !== "unsupported";
  const restartEngine = useRestartEngine();
  const resources = useQuery({ queryKey: ["engine", "resources", engine], queryFn: () => api.engineResources(engine) });
  const [draft, setDraft] = useState<ResourceValues | null>(null);
  const [saving, setSaving] = useState(false);
  const busy = saving ? "save" : restarting ? "restart" : null;

  useEffect(() => {
    if (resources.data) setDraft(resources.data.values);
  }, [resources.data]);

  const restart = (_data: EngineResources, afterSave: boolean) =>
    restartEngine(afterSave ? { title: `Restart ${engineName} to apply?`, doneDetail: "New resource settings are in effect." } : {});

  if (resources.isPending) return <div className="resources-loading skeleton" style={{ height: "6rem" }} aria-label="Loading engine resources" />;
  if (resources.error)
    return (
      <Banner tone="danger" icon={TriangleExclamationPoint} title="Couldn't read engine resources">
        {resources.error.message}
      </Banner>
    );
  const data = resources.data;
  const values = draft ?? data.values;
  const has = (f: ResourceField) => data.fields.includes(f);
  const set = (patch: Partial<ResourceValues>) => setDraft({ ...values, ...patch });
  const dirty = !same(values, data.values);
  const hostMemory = data.hostMemoryBytes ?? 16 * GB;

  const save = async (andRestart: boolean) => {
    setSaving(true);
    try {
      await api.engineSetResources(engine, values);
      await resources.refetch();
    } catch (e) {
      notify({ tone: "danger", title: "Couldn't save resource settings", description: (e as Error).message }, "failure");
      return;
    } finally {
      setSaving(false);
    }
    if (andRestart) await restart(data, true);
    else notify({ tone: "ok", title: "Saved", description: `${engineName} uses the new settings after it restarts.` }, "info");
  };

  const footnote: ReactNode = data.location && (
    <span className="resources-where">
      Stored in <span className="mono">{data.location}</span>
    </span>
  );

  if (!data.editable) {
    return (
      <div className="resources">
        <p className="resources-reason">{data.reason}</p>
        {canRestart && (
          <div className="resources-actions">
            <span className="toolbar-spacer" />
            <Button icon={RotateCw} isPending={busy === "restart"} onPress={() => void restart(data, false)}>
              Restart Engine
            </Button>
          </div>
        )}
      </div>
    );
  }

  return (
    <div className="resources">
      <div className="resources-grid">
        {has("cpus") && (
          <ResourceSlider
            icon={Cpu}
            label="Processors"
            value={values.cpus}
            fallback={data.hostCpus}
            min={1}
            max={data.hostCpus}
            step={1}
            format={(v) => pluralize(v, "CPU")}
            defaultLabel={`All ${data.hostCpus} (default)`}
            onChange={(v) => set({ cpus: v })}
          />
        )}
        {has("memory") && (
          <ResourceSlider
            icon={MemoryStick}
            label="Memory"
            value={values.memoryBytes}
            fallback={Math.round(hostMemory / 2 / GB) * GB}
            min={GB}
            max={Math.max(2 * GB, Math.floor(hostMemory / GB) * GB)}
            step={GB}
            format={sizeLabel}
            defaultLabel={`Half of this PC (default)`}
            onChange={(v) => set({ memoryBytes: v })}
          />
        )}
        {has("disk") && (
          <ResourceSlider
            icon={HardDrive}
            label="Disk limit"
            value={values.diskBytes}
            fallback={1024 * GB}
            min={32 * GB}
            max={2048 * GB}
            step={32 * GB}
            format={sizeLabel}
            defaultLabel="1 TB (default)"
            onChange={(v) => set({ diskBytes: v })}
          />
        )}
        {has("idle") && (
          <ResourceSlider
            icon={Timer}
            label="Shut down when idle after"
            value={values.idleSeconds}
            fallback={30}
            min={10}
            max={1800}
            step={10}
            format={idleLabel}
            defaultLabel="30 seconds (default)"
            onChange={(v) => set({ idleSeconds: v })}
          />
        )}
      </div>
      {has("exposePorts") && (
        <Switch className="setting switch resources-switch" isSelected={values.exposePorts ?? false} onChange={(v) => set({ exposePorts: v })}>
          <span className="setting-text">
            <span className="setting-label">Publish ports to your network</span>
            <span className="setting-hint">Off, published ports only answer on this computer (127.0.0.1). On, other devices on your network can reach them too.</span>
          </span>
          <span className="switch-track" aria-hidden="true">
            <span className="switch-thumb" />
          </span>
        </Switch>
      )}
      {has("rootful") && (
        <Switch className="setting switch resources-switch" isSelected={values.rootful ?? false} onChange={(v) => set({ rootful: v })}>
          <span className="setting-text">
            <span className="setting-label">Rootful</span>
            <span className="setting-hint">
              Runs containers as root inside the machine. Needed for memory and CPU limits and memory stats on WSL. Rootful and rootless keep separate images and containers.
            </span>
          </span>
          <span className="switch-track" aria-hidden="true">
            <span className="switch-thumb" />
          </span>
        </Switch>
      )}
      {data.apiEndpoint && (
        <p className="resources-where">
          Docker API clients and tools can use this engine with <span className="mono">DOCKER_HOST={data.apiEndpoint}</span>{" "}
          <CopyButton value={data.apiEndpoint} label="Copy DOCKER_HOST" />
        </p>
      )}
      <div className="resources-actions">
        {footnote}
        <span className="toolbar-spacer" />
        {dirty ? (
          <>
            <Button variant="quiet" isDisabled={busy !== null} onPress={() => setDraft(data.values)}>
              Revert
            </Button>
            <Button isPending={busy === "save"} isDisabled={busy !== null} onPress={() => void save(false)}>
              Save
            </Button>
            <Button variant="primary" icon={RotateCw} isPending={busy === "restart"} isDisabled={busy !== null} onPress={() => void save(true)}>
              Save and Restart
            </Button>
          </>
        ) : (
          <Button icon={RotateCw} isPending={busy === "restart"} onPress={() => void restart(data, false)}>
            Restart Engine
          </Button>
        )}
      </div>
    </div>
  );
}
