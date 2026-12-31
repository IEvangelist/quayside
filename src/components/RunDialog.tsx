import { useQueryClient } from "@tanstack/react-query";
import { Check, ChevronRight, Info, LoaderCircle, Plus, ShieldCheck, TriangleExclamationPoint, X } from "lucide-react";
import { useEffect, useId, useMemo, useRef, useState } from "react";
import { Button as AriaButton, Checkbox, Dialog, Heading, Input, Label, Modal, ModalOverlay, Text, TextField } from "react-aria-components";
import { api, supportOf, type EngineErrorPayload, type RecreatePhase, type RunSpec } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useActiveKind, useEngine } from "../lib/engine";
import { runNote, useContainerNetwork } from "../lib/engineNetwork";
import { useRefusal } from "../lib/org";
import { useContainers, useVolumes } from "../lib/queries";
import { useInspect } from "../lib/detailQueries";
import { platform } from "../lib/platform";
import { runtimeLabel, useSandboxIsolation } from "../lib/sandboxes";
import { blockingRange, programName, rangeText, useOwners, useReserved, useSettled } from "../lib/endpoints";
import { useEngineGpus } from "../lib/gpus";
import { fieldOf, specGpus } from "../lib/gpuDetails";
import { podmanSupport, secretMountProblem, useSecrets } from "../lib/podman";
import { useFeature } from "../lib/features";
import { deviceParts, deviceProblem, deviceSpec } from "../lib/usbDevices";
import { DevicesField, type DeviceRow } from "./DevicesField";
import { T, useT, type Translate } from "../lib/i18n";
import { formatList } from "../lib/lists";
import { buildOf, fit as windowsFit, useWindowsHost, windowsContainerPath } from "../lib/windowsContainers";
import { GpuField, type GpuMode } from "./Gpus";
import { RefusalBanner } from "./RefusalBanner";
import { SecretsField, type SecretRow } from "./podman/SecretsField";
import { Banner, Button, DialogBody, IconButton, PlayIcon, Segmented } from "./ui";

const FOLDER_EXAMPLE = { windows: String.raw`C:\projects\app`, macos: "/Users/you/projects/app", linux: "/home/you/projects/app" }[platform];

type PortRow = { id: number; host: string; container: string; protocol: "tcp" | "udp" };
type EnvRow = { id: number; key: string; value: string };
type VolumeRow = { id: number; source: string; target: string; readOnly: boolean };
type Restart = NonNullable<RunSpec["restart"]>;
type Isolation = NonNullable<RunSpec["isolation"]>;
/** The sections More Options holds, in the order the dialog shows them. Name and Ports are always open. */
type MoreSection = "env" | "volumes" | "secrets" | "command" | "limits" | "gpus" | "devices" | "isolation" | "kernel" | "restart";

let nextId = 1;
const newId = () => nextId++;

interface ImageConfig {
  Config?: { ExposedPorts?: Record<string, unknown> | null; Cmd?: string[] | null; Entrypoint?: string[] | null };
  Os?: string;
  OsVersion?: string;
  Architecture?: string;
}

const portNumber = (value: string) => {
  const n = Number(value);
  return value.trim() !== "" && Number.isInteger(n) && n >= 1 && n <= 65535 ? n : null;
};

/** An existing container whose settings the dialog edits instead of running a new one. */
export interface EditTarget {
  containerId: string;
  spec: RunSpec;
  running: boolean;
  focus?: "ports" | "restart" | "limits" | "gpus";
}

const MB = 1024 * 1024;

const phaseText = (t: Translate): Record<RecreatePhase, string> => ({
  stopping: t("run.phase.stopping", "Stopping the container. Apps that ignore the stop signal take about 10 seconds…"),
  removing: t("run.phase.removing", "Removing the old container…"),
  starting: t("run.phase.starting", "Starting the new container…"),
  creating: t("run.phase.creating", "Creating the new container…"),
  restoring: t("run.phase.restoring", "The new settings failed. Putting the previous container back…"),
});

/** Comparable form of a spec, so "nothing changed" and "only the restart policy changed" are exact. */
function normalize(spec: RunSpec, withoutRestart = false) {
  return JSON.stringify({
    ...spec,
    command: spec.command?.trim() || null,
    restart: withoutRestart ? null : (spec.restart ?? "no"),
    cpus: spec.cpus ?? null,
    memoryBytes: spec.memoryBytes ?? null,
    labels: spec.labels ?? [],
    network: spec.network ?? null,
    user: spec.user ?? null,
    workdir: spec.workdir ?? null,
    gpus: spec.gpus ?? null,
    gpuDriver: spec.gpus ? (spec.gpuDriver ?? null) : null,
    devices: spec.devices?.length ? spec.devices : null,
    pod: spec.pod ?? null,
    secrets: spec.secrets?.length ? spec.secrets : null,
    // Quayside's Windows engine runs containers with process isolation unless told otherwise.
    isolation: spec.isolation === "hyperv" ? "hyperv" : null,
  });
}

/**
 * Runs an image as a new container with published ports, environment variables, volumes, a
 * command override, limits and a restart policy. Ports the image exposes are pre-filled. Given an
 * `edit` target, it edits that container instead: restart-policy-only changes apply in place where
 * the engine allows it, and anything else recreates the container with the same name.
 *
 * Name and Ports are always open; the other sections wait under More Options until it's opened,
 * except one that holds something (an edited container's settings, a warning, or the field an edit
 * was opened at), which shows on its own and stays while the dialog has this image.
 *
 * `pulling` is a pull Pull and Run started for this image: the dialog says how it's going, and Run
 * Container waits for it rather than have the engine pull the image a second time.
 */
export function RunDialog({
  image,
  edit = null,
  pulling = null,
  onClose,
  onRecreated,
}: {
  image: string | null;
  edit?: EditTarget | null;
  pulling?: Promise<boolean> | null;
  onClose: () => void;
  onRecreated?: (id: string) => void;
}) {
  const engine = useActiveKind();
  const { activeInfo } = useEngine();
  const target = edit?.spec.image ?? image;
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  const inspect = useInspect("image", target ?? undefined);
  // Only a missing image is pulled, so only then can the organization's registries refuse it.
  const refusal = useRefusal(!edit && target && inspect.isError ? target : null);
  const containers = useContainers();
  const volumes = useVolumes();
  const volumeListId = useId();
  // Each section's column labels, which name its fields together with the row's number (WCAG 3.3.2).
  const cols = useId();
  const form = useRef<HTMLFormElement>(null);

  const [name, setName] = useState("");
  const [ports, setPorts] = useState<PortRow[]>([]);
  const [env, setEnv] = useState<EnvRow[]>([]);
  const [mounts, setMounts] = useState<VolumeRow[]>([]);
  const [command, setCommand] = useState("");
  const [restart, setRestart] = useState<Restart>("no");
  const [cpus, setCpus] = useState("");
  const [memory, setMemory] = useState("");
  const [runtime, setRuntime] = useState("");
  const [isolationChoice, setIsolationChoice] = useState<Isolation>("process");
  const t = useT();
  const [gpuMode, setGpuMode] = useState<GpuMode>("none");
  const [gpuChosen, setGpuChosen] = useState<string[]>([]);
  const [deviceRows, setDeviceRows] = useState<DeviceRow[]>([]);
  // Devices show while their Labs flag is on, or when the container being edited has some.
  const usbOn = useFeature("usb-devices");
  const showDevices = usbOn || deviceRows.length > 0 || !!edit?.spec.devices?.length;
  const [secretRows, setSecretRows] = useState<SecretRow[]>([]);
  // Podman's secrets: the section shows only where the engine has them.
  const secretsOk = podmanSupport(activeInfo, "secrets").ok;
  const secretNames = useSecrets(secretsOk && target !== null).data?.map((s) => s.name);
  const isolation = useSandboxIsolation(edit || target === null ? null : engine);
  const isolating = (isolation.data?.runtimes ?? []).filter((r) => r.name && r.check?.ok);
  const [submitted, setSubmitted] = useState(false);
  const [pending, setPending] = useState(false);
  const [phase, setPhase] = useState<RecreatePhase | null>(null);
  const [error, setError] = useState<EngineErrorPayload | null>(null);
  const [moreOpen, setMoreOpen] = useState(false);
  // Sections shown for what they held when the dialog loaded, or when More Options closed over them.
  const [kept, setKept] = useState<ReadonlySet<MoreSection>>(() => new Set());
  // Counts loads, so the sections to keep are read once the loaded values have rendered.
  const [loads, setLoads] = useState(0);
  const moreId = useId();
  const [pull, setPull] = useState<"pulling" | "pulled" | "failed" | null>(null);
  const [waiting, setWaiting] = useState(false);
  // Closing the dialog while Run Container waits for the pull means not running it after all.
  const leftWhileWaiting = useRef(false);

  const config = (inspect.data as ImageConfig | undefined)?.Config;
  // Windows containers: how the image's build runs on this PC, and whether Hyper-V is there to run older ones.
  const onWindows = engine === "windows";
  const windowsHost = useWindowsHost(onWindows && target !== null).data;
  const imageOs = inspect.data as ImageConfig | undefined;
  const imageFit = onWindows && windowsHost && imageOs?.Os ? windowsFit(windowsHost.host, imageOs.Os, imageOs.Architecture ?? null, buildOf(imageOs.OsVersion)) : null;
  // What Settings > Network passes to new containers: the proxy and the added certificates.
  const passed = runNote(useContainerNetwork(target !== null && !edit).data);

  // Reset for each image (pre-filling the ports it declares with EXPOSE), or load the container being edited.
  useEffect(() => {
    if (!target) return;
    const s = edit?.spec;
    setName(s?.name ?? "");
    setEnv((s?.env ?? []).map((e) => ({ id: newId(), ...e })));
    setMounts((s?.volumes ?? []).map((m) => ({ id: newId(), ...m })));
    setSecretRows((s?.secrets ?? []).map((m) => ({ id: newId(), ...m })));
    setCommand(s?.command ?? "");
    setRestart(s?.restart ?? "no");
    setCpus(s?.cpus ? String(Number(s.cpus.toFixed(2))) : "");
    setMemory(s?.memoryBytes ? String(Math.round(s.memoryBytes / MB)) : "");
    setRuntime("");
    setIsolationChoice(s?.isolation ?? "process");
    const gpus = fieldOf(s?.gpus);
    setGpuMode(gpus.mode);
    setGpuChosen(gpus.chosen);
    setDeviceRows((s?.devices ?? []).map((d) => ({ id: newId(), ...deviceParts(d) })));
    setSubmitted(false);
    setError(null);
    setMoreOpen(false);
    setLoads((n) => n + 1);
    setPorts((s?.ports ?? []).map((p) => ({ id: newId(), host: p.hostPort == null ? "" : String(p.hostPort), container: String(p.containerPort), protocol: p.protocol })));
  }, [target, edit]);

  useEffect(() => {
    if (!pulling) {
      setPull(null);
      return;
    }
    let current = true;
    setPull("pulling");
    // Activity refreshes the engine's image reads when a pull ends, so the image's ports and command fill in then.
    void pulling.then((ok) => current && setPull(ok ? "pulled" : "failed"));
    return () => {
      current = false;
    };
  }, [pulling]);

  useEffect(() => {
    const exposed = Object.keys(config?.ExposedPorts ?? {});
    if (!image || edit || exposed.length === 0) return;
    setPorts((current) =>
      current.length > 0
        ? current
        : exposed.map((key) => {
            const [port, protocol] = key.split("/");
            return { id: newId(), host: port, container: port, protocol: protocol === "udp" ? "udp" : "tcp" };
          }),
    );
  }, [config, image, edit]);

  // Editing from a specific fact tile opens the dialog at that section.
  useEffect(() => {
    if (!edit?.focus) return;
    const timer = window.setTimeout(() => {
      const section = form.current?.querySelector<HTMLElement>(`[data-section="${edit.focus}"]`);
      section?.scrollIntoView({ block: "nearest" });
      // i18n-ignore: CSS selector
      section?.querySelector<HTMLElement>("input, button")?.focus();
    }, 80);
    return () => window.clearTimeout(timer);
  }, [edit]);

  // An image only Hyper-V runs here starts on Hyper-V, when this PC has it.
  const needsHyperv = !edit && imageFit?.fit === "hyperv" && !!windowsHost?.hyperv;
  useEffect(() => {
    if (needsHyperv) setIsolationChoice("hyperv");
  }, [needsHyperv, target]);

  const takenPorts = useMemo(() => {
    const map = new Map<string, string>();
    for (const c of containers.data ?? []) {
      if (c.state !== "running" || c.id === edit?.containerId) continue;
      for (const p of c.ports) if (p.hostPort != null) map.set(`${p.hostPort}/${p.protocol}`, c.name);
    }
    return map;
  }, [containers.data, edit?.containerId]);

  // Windows' reserved ranges (the same ones Compose preflight and the Ports page read) and the
  // programs on the typed host ports, asked once typing settles.
  const reserved = useReserved(target !== null);
  const typed = useSettled(
    useMemo(() => [...new Set(ports.flatMap((p) => (p.protocol === "tcp" ? [portNumber(p.host)] : [])).filter((n): n is number => n != null))], [ports]),
    400,
  );
  const owners = useOwners(typed, target !== null);
  const ownPorts = useMemo(() => new Set((edit?.spec.ports ?? []).map((p) => p.hostPort)), [edit]);

  const portProblem = (row: PortRow): string | null => {
    if (portNumber(row.container) == null) return t("run.ports.containerInvalid", "Enter a container port from 1 to 65535.");
    if (row.host.trim() !== "" && portNumber(row.host) == null) return t("run.ports.hostInvalid", "Enter a host port from 1 to 65535, or leave it empty for a random one.");
    const host = portNumber(row.host);
    if (host != null) {
      const owner = takenPorts.get(`${host}/${row.protocol}`);
      if (owner) return t("run.ports.taken", "Port {{port}} is already published by {{owner}}.", { port: String(host), owner });
      if (ports.some((p) => p.id !== row.id && portNumber(p.host) === host && p.protocol === row.protocol)) return t("run.ports.twice", "Port {{port}} is used twice.", { port: String(host) });
      const range = row.protocol === "tcp" && !ownPorts.has(host) ? blockingRange(reserved.data?.ranges, host) : null;
      if (range) return t("run.ports.reserved", "Windows reserved ports {{range}}, so no program can use {{port}}. Pick a port outside that range.", { range: rangeText(range), port: String(host) });
    }
    return null;
  };
  /** A program already listening on the host port: the container likely won't start, but Quayside can't be sure, so it only says so. */
  const portWarning = (row: PortRow): string | null => {
    const host = portNumber(row.host);
    if (host == null || row.protocol !== "tcp" || ownPorts.has(host) || takenPorts.has(`${host}/tcp`)) return null;
    const holder = owners.data?.find((o) => o.port === host && o.protocol === "tcp");
    return holder ? t("run.ports.listening", "{{program}} is listening on port {{port}}, so the container may not start.", { program: programName(holder), port: String(host) }) : null;
  };
  const envProblem = (row: EnvRow) => (/^[A-Za-z_][A-Za-z0-9_]*$/.test(row.key.trim()) ? null : t("run.env.invalid", "Use letters, numbers and _, not starting with a number."));
  const mountsSupport = supportOf(activeInfo, "mounts.local");
  // An engine on another computer mounts named volumes and folders on its own host, never this PC's.
  const mountsElsewhere = mountsSupport?.support === "unsupported" ? mountsSupport.reason : null;
  const mountProblem = (row: VolumeRow) =>
    !row.source.trim()
      ? mountsElsewhere
        ? t("run.volumes.sourceMissingRemote", "Choose a volume, or a folder on the engine's host.")
        : t("run.volumes.sourceMissing", "Choose a volume or a folder on this PC.")
      : mountsElsewhere && !row.source.trim().startsWith("/") && !/^[A-Za-z0-9][A-Za-z0-9_.-]*$/.test(row.source.trim())
        ? mountsElsewhere
        : onWindows
          ? windowsContainerPath(row.target.trim())
            ? null
            : t("run.volumes.windowsPath", "Use an absolute path inside the container, like C:\\data.")
          : !row.target.trim().startsWith("/")
            ? t("run.volumes.path", "Use an absolute path inside the container, like /data.")
            : null;

  const cpuValue = cpus.trim() === "" ? null : Number(cpus);
  const memoryValue = memory.trim() === "" ? null : Number(memory);
  const limitProblem =
    cpuValue != null && !(cpuValue > 0 && cpuValue <= 1024)
      ? t("run.limits.cpusInvalid", "Enter CPUs as a number above 0, like 0.5 or 2, or leave it empty for no limit.")
      : memoryValue != null && !(Number.isInteger(memoryValue) && memoryValue >= 6)
        ? t("run.limits.memoryInvalid", "Enter memory in whole megabytes, at least 6, or leave it empty for no limit.")
        : null;
  const problems = [...ports.map(portProblem), ...env.map(envProblem), ...mounts.map(mountProblem), ...(secretsOk ? secretRows.map((m) => secretMountProblem(m, secretNames)) : []), limitProblem].filter(Boolean);
  const gpuStatus = useEngineGpus(target !== null ? engine : null);
  // A count shows as All; an edited container keeps its count unless GPUs change.
  const gpus = gpuMode === "all" && typeof edit?.spec.gpus === "number" ? edit.spec.gpus : specGpus(gpuMode, gpuChosen);
  const gpuProblem = gpuMode === "choose" && gpuChosen.length === 0 ? t("run.gpus.noneChosen", "Choose at least one GPU, or None.") : null;
  if (gpuProblem) problems.push(gpuProblem);
  if (showDevices) problems.push(...deviceRows.map((r) => deviceProblem(r.host, r.inside)).filter(Boolean));
  // Windows containers reach the GPU through its device class, which Hyper-V's VM doesn't have.
  const isolationProblem =
    onWindows && isolationChoice === "hyperv" && gpus !== null ? t("run.isolation.gpu", "Containers with Hyper-V isolation can't reach the GPU. Choose Process, or no GPU.") : null;
  if (isolationProblem) problems.push(isolationProblem);
  const canUpdateInPlace = supportOf(activeInfo, "containers.update")?.support === "available";
  const limitsSupport = supportOf(activeInfo, "containers.limits");
  const limitsUnsupported = limitsSupport?.support === "unsupported" ? limitsSupport.reason : null;
  const defaultCommand = [...(config?.Entrypoint ?? []), ...(config?.Cmd ?? [])].join(" ");
  const isolationWarning = imageFit && (imageFit.fit === "no" || (imageFit.fit === "hyperv" && isolationChoice !== "hyperv")) ? imageFit.reason : null;

  // What each section under More Options holds: a value, or something it has to say.
  const filled: Record<MoreSection, boolean> = {
    // What Settings > Network passes to new containers is in effect a value they get.
    env: env.length > 0 || (!edit && !!passed),
    volumes: mounts.length > 0,
    secrets: secretRows.length > 0,
    command: command.trim() !== "",
    limits: cpus.trim() !== "" || memory.trim() !== "",
    gpus: gpuMode !== "none",
    devices: deviceRows.length > 0,
    isolation: isolationChoice !== "process" || !!isolationWarning || !!isolationProblem,
    kernel: runtime !== "",
    restart: restart !== "no",
  };
  const offered: MoreSection[] = [
    "env",
    "volumes",
    ...(secretsOk ? (["secrets"] as const) : []),
    "command",
    "limits",
    "gpus",
    ...(showDevices ? (["devices"] as const) : []),
    ...(onWindows ? (["isolation"] as const) : []),
    ...(isolating.length > 0 ? (["kernel"] as const) : []),
    "restart",
  ];
  const onItsOwn = (s: MoreSection) => kept.has(s) || filled[s] || edit?.focus === s;
  const shown = new Set(offered.filter((s) => moreOpen || onItsOwn(s)));
  const folded = offered.filter((s) => !onItsOwn(s));
  const sectionName: Record<MoreSection, string> = {
    env: t("run.env.label", "Environment variables"),
    volumes: t("run.volumes.label", "Volumes"),
    secrets: t("secretsField.label", "Secrets"),
    command: t("run.command.label", "Command"),
    limits: t("run.limits.label", "Limits"),
    gpus: t("gpusPanel.field.label", "GPUs"),
    devices: t("devicesField.legend", "Devices"),
    isolation: t("run.isolation.label", "Isolation"),
    kernel: t("run.kernel.label", "Kernel"),
    restart: t("run.restart.label", "Restart"),
  };
  // Once the loaded values have rendered, the sections holding them stay open for this image.
  useEffect(() => {
    setKept(new Set(offered.filter((s) => filled[s])));
    // eslint-disable-next-line react-hooks/exhaustive-deps -- read once per load, not on every keystroke.
  }, [loads]);
  const toggleMore = () => {
    // Closing keeps what was filled in on screen, so nothing typed goes out of sight.
    if (moreOpen) setKept(new Set([...kept, ...offered.filter((s) => filled[s])]));
    setMoreOpen(!moreOpen);
  };
  const close = () => {
    if (waiting) leftWhileWaiting.current = true;
    onClose();
  };

  const submit = async () => {
    setSubmitted(true);
    if (!target || problems.length > 0) return;
    const spec: RunSpec = {
      ...(edit?.spec ?? {}),
      image: target,
      name: name.trim() || undefined,
      ports: ports.map((p) => ({ hostPort: portNumber(p.host), containerPort: portNumber(p.container)!, protocol: p.protocol })),
      env: env.map((e) => ({ key: e.key.trim(), value: e.value })),
      volumes: mounts.map((m) => ({ source: m.source.trim(), target: m.target.trim(), readOnly: m.readOnly })),
      command: command.trim() || undefined,
      restart,
      cpus: cpuValue,
      memoryBytes: memoryValue == null ? null : memoryValue * MB,
      ...(edit ? {} : { runtime: runtime || null }),
      gpus,
      // A container keeps the way it reached its GPUs; new ones use the engine's.
      gpuDriver: gpus === null ? null : edit?.spec.gpus && edit.spec.gpuDriver ? edit.spec.gpuDriver : (gpuStatus.data?.driver ?? null),
      ...(showDevices ? { devices: deviceRows.map((r) => deviceSpec(r.host, r.inside, r.permissions)) } : {}),
      ...(secretsOk ? { secrets: secretRows.map((m) => ({ name: m.name.trim(), env: m.env, target: m.target?.trim() || null })) } : {}),
      ...(onWindows ? { isolation: isolationChoice } : {}),
    };
    if (edit && normalize(spec) === normalize(edit.spec)) {
      onClose();
      return;
    }
    if (pulling && pull === "pulling") {
      leftWhileWaiting.current = false;
      setWaiting(true);
      await pulling;
      setWaiting(false);
      if (leftWhileWaiting.current) return;
    }
    setPending(true);
    setError(null);
    try {
      if (edit && canUpdateInPlace && normalize(spec, true) === normalize(edit.spec, true)) {
        await api.updateRestart(engine, edit.containerId, restart);
        void queryClient.invalidateQueries({ queryKey: [engine, "containers"] });
        notify({ tone: "ok", title: t("run.done.restartUpdated", "Updated the restart policy for {{name}}", { name: spec.name ?? "" }) }, "success");
      } else if (edit) {
        const id = await api.recreateContainer(engine, edit.containerId, spec, edit.spec, edit.running, setPhase);
        void queryClient.invalidateQueries({ queryKey: [engine, "containers"] });
        notify({ tone: "ok", title: t("run.done.recreated", "Recreated {{name}} with the new settings", { name: spec.name ?? "" }) }, "success");
        if (id) onRecreated?.(id);
      } else {
        const id = await api.runContainer(engine, spec);
        void queryClient.invalidateQueries({ queryKey: [engine, "containers"] });
        notify(
          { tone: "ok", title: t("run.done.started", "Started {{name}}", { name: spec.name ?? target }), action: id ? { label: t("run.done.view", "View Container"), href: `/containers/${encodeURIComponent(id)}` } : undefined },
          "success",
        );
      }
      onClose();
    } catch (e) {
      setError(e as EngineErrorPayload);
      void queryClient.invalidateQueries({ queryKey: [engine, "containers"] });
    } finally {
      setPending(false);
      setPhase(null);
    }
  };
  return (
    <ModalOverlay className="modal-overlay" isOpen={target !== null} onOpenChange={(open) => !open && !pending && close()} isDismissable={!pending}>
      <Modal className="modal modal-wide">
        <Dialog className="dialog">
          <form
            ref={form}
            className="run-form"
            onSubmit={(event) => {
              event.preventDefault();
              void submit();
            }}
          >
            <div className="dialog-header">
              <Heading slot="title" className="dialog-title">
                {edit ? t("run.editTitle", "Edit {{name}}", { name: edit.spec.name ?? "" }) : t("run.title", "Run a Container")}
              </Heading>
              <p className="muted mono" translate="no">
                {target}
              </p>
              {pull && (
                <p className="run-pull" role="status" data-state={pull}>
                  {pull === "pulling" ? (
                    <LoaderCircle className="run-pull-spinner" size={14} aria-hidden="true" />
                  ) : pull === "pulled" ? (
                    <Check size={14} aria-hidden="true" />
                  ) : (
                    <TriangleExclamationPoint size={14} aria-hidden="true" />
                  )}
                  <span>
                    {pull === "pulling"
                      ? t("run.pull.pulling", "Pulling the image. Run Container waits for it to finish.")
                      : pull === "pulled"
                        ? t("run.pull.pulled", "Pulled the image.")
                        : t("run.pull.failed", "The pull didn't finish, so Run Container pulls the image again. Activity says why it stopped.")}
                  </span>
                </p>
              )}
            </div>

            <DialogBody>
            {error && (
              <Banner tone="danger" icon={TriangleExclamationPoint} title={edit ? t("run.failed.edit", "The changes weren't applied") : t("run.failed.run", "The container didn't start")}>
                {error.message}
              </Banner>
            )}

            {refusal && <RefusalBanner refusal={refusal}>{t("run.refused", "The image isn't on this engine, and Quayside won't pull it from there.")}</RefusalBanner>}

            {edit && (
              <Banner tone="info" icon={Info} title={canUpdateInPlace ? t("run.edit.inPlace.title", "Restart policy changes apply right away") : t("run.edit.recreate.title", "Applying recreates this container")}>
                {canUpdateInPlace
                  ? t("run.edit.inPlace.body", "Other changes recreate it with the same name. Volumes and mounted folders keep their data; other files inside it are lost. If it won't start, Quayside restores the previous one.")
                  : t("run.edit.recreate.body", "It keeps its name. Volumes and mounted folders keep their data; other files inside it are lost. If it won't start, Quayside restores the previous one.")}
              </Banner>
            )}

            {!edit && (
              <TextField className="field" value={name} onChange={setName} name="container-name">
                <Label className="field-label">{t("run.name.label", "Name")}</Label>
                <Input className="input mono" placeholder={t("run.name.placeholder", "Leave empty for a generated name…")} spellCheck={false} autoComplete="off" />
              </TextField>
            )}

            <fieldset className="run-section" data-section="ports">
              <legend className="field-label">{t("run.ports.label", "Ports")}</legend>
              <Text className="field-description">
                {t("run.ports.hint", { windows: "Publish container ports to Windows. Leave the host port empty to pick a free one.", other: "Publish container ports to this computer. Leave the host port empty to pick a free one." }, { select: platform })}
              </Text>
              {ports.length > 0 && (
                <div className="run-table run-table-port">
                  <span className="run-col" id={`${cols}-host`}>
                    {t("run.ports.host", "Host port")}
                  </span>
                  <span />
                  <span className="run-col" id={`${cols}-container`}>
                    {t("run.ports.container", "Container port")}
                  </span>
                  <span className="run-col" id={`${cols}-protocol`}>
                    {t("run.ports.protocol", "Protocol")}
                  </span>
                  <span />
                  {ports.map((row, i) => {
                    const problem = submitted || row.host || row.container ? portProblem(row) : null;
                    const warning = problem ? null : portWarning(row);
                    const update = (patch: Partial<PortRow>) => setPorts((list) => list.map((p) => (p.id === row.id ? { ...p, ...patch } : p)));
                    const number = `${cols}-port-${row.id}`;
                    return (
                      <div key={row.id} className="run-row-wrap">
                        <div className="run-row run-row-port">
                          <span id={number} hidden>
                            {i + 1}
                          </span>
                          <Input
                            className="input mono"
                            aria-labelledby={`${cols}-host ${number}`}
                            inputMode="numeric"
                            placeholder={t("run.ports.hostPlaceholder", "Host…")}
                            value={row.host}
                            onChange={(e) => update({ host: e.target.value })}
                            aria-invalid={!!problem || undefined}
                          />
                          <span className="subtle" aria-hidden="true">
                            →
                          </span>
                          <Input
                            className="input mono"
                            aria-labelledby={`${cols}-container ${number}`}
                            inputMode="numeric"
                            placeholder={t("run.ports.containerPlaceholder", "Container…")}
                            value={row.container}
                            onChange={(e) => update({ container: e.target.value })}
                          />
                          <Segmented
                            label={t("run.ports.protocol", "Protocol")}
                            labelledBy={`${cols}-protocol ${number}`}
                            value={row.protocol}
                            onChange={(protocol) => update({ protocol })}
                            options={[
                              { id: "tcp", label: "TCP" },
                              { id: "udp", label: "UDP" },
                            ]}
                          />
                          <IconButton
                            size="sm"
                            label={t("run.ports.remove", "Remove port {{number}}", { number: i + 1 })}
                            icon={X}
                            onPress={() => setPorts((list) => list.filter((p) => p.id !== row.id))}
                          />
                        </div>
                        {problem && (
                          <p className="field-error" role="alert">
                            {problem}
                          </p>
                        )}
                        {warning && (
                          <p className="field-warning" role="status">
                            <TriangleExclamationPoint size={14} aria-hidden="true" />
                            <span>{warning}</span>
                          </p>
                        )}
                      </div>
                    );
                  })}
                </div>
              )}
              <Button size="sm" variant="quiet" icon={Plus} onPress={() => setPorts((list) => [...list, { id: newId(), host: "", container: "", protocol: "tcp" }])}>
                {t("run.ports.add", "Add Port")}
              </Button>
            </fieldset>

            {(moreOpen || folded.length > 0) && (
              <AriaButton className="netc-disclosure run-more-toggle" aria-expanded={moreOpen} aria-controls={moreOpen ? moreId : undefined} onPress={toggleMore}>
                <ChevronRight size={14} className="netc-chevron" aria-hidden="true" />
                <span className="run-more-label">{t("run.more.toggle", "More Options")}</span>
                {!moreOpen && <span className="subtle truncate">{formatList(folded.map((s) => sectionName[s]), "unit")}</span>}
              </AriaButton>
            )}

            <div id={moreId} className="run-more">
            {shown.has("env") && (
            <fieldset className="run-section" data-section="env">
              <legend className="field-label">{t("run.env.label", "Environment variables")}</legend>
              {!edit && passed && (
                <p className="run-passed" role="note">
                  <ShieldCheck className="run-passed-icon" size={14} aria-hidden="true" />
                  <span>
                    <span className="run-passed-title">{passed.title}.</span> {passed.detail}
                  </span>
                </p>
              )}
              {env.length > 0 && (
                <div className="run-table run-table-env">
                  <span className="run-col" id={`${cols}-name`}>
                    {t("run.env.name", "Variable name")}
                  </span>
                  <span />
                  <span className="run-col" id={`${cols}-value`}>
                    {t("run.env.value", "Value")}
                  </span>
                  <span />
                  {env.map((row, i) => {
                    const problem = submitted || row.key ? envProblem(row) : null;
                    const update = (patch: Partial<EnvRow>) => setEnv((list) => list.map((e) => (e.id === row.id ? { ...e, ...patch } : e)));
                    const number = `${cols}-env-${row.id}`;
                    return (
                      <div key={row.id} className="run-row-wrap">
                        <div className="run-row run-row-env">
                          <span id={number} hidden>
                            {i + 1}
                          </span>
                          <Input
                            className="input mono"
                            aria-labelledby={`${cols}-name ${number}`}
                            placeholder={t("run.env.namePlaceholder", "NAME…")}
                            value={row.key}
                            onChange={(e) => update({ key: e.target.value })}
                            spellCheck={false}
                          />
                          <span className="subtle" aria-hidden="true">
                            =
                          </span>
                          <Input
                            className="input mono"
                            aria-labelledby={`${cols}-value ${number}`}
                            placeholder={t("run.env.valuePlaceholder", "value…")}
                            value={row.value}
                            onChange={(e) => update({ value: e.target.value })}
                            spellCheck={false}
                            autoComplete="off"
                          />
                          <IconButton
                            size="sm"
                            label={t("run.env.remove", "Remove variable {{number}}", { number: i + 1 })}
                            icon={X}
                            onPress={() => setEnv((list) => list.filter((e) => e.id !== row.id))}
                          />
                        </div>
                        {problem && <p className="field-error">{problem}</p>}
                      </div>
                    );
                  })}
                </div>
              )}
              <Button size="sm" variant="quiet" icon={Plus} onPress={() => setEnv((list) => [...list, { id: newId(), key: "", value: "" }])}>
                {t("run.env.add", "Add Variable")}
              </Button>
            </fieldset>
            )}

            {shown.has("volumes") && (
            <fieldset className="run-section" data-section="volumes">
              <legend className="field-label">{t("run.volumes.label", "Volumes")}</legend>
              <Text className="field-description">{mountsElsewhere ?? t("run.volumes.hint", "Mount a named volume, or a folder like {{example}}.", { example: FOLDER_EXAMPLE })}</Text>
              <datalist id={volumeListId}>
                {(volumes.data ?? []).map((v) => (
                  <option key={v.name} value={v.name} />
                ))}
              </datalist>
              {mounts.length > 0 && (
                <div className="run-table run-table-volume">
                  <span className="run-col" id={`${cols}-source`}>
                    {t("run.volumes.source", "Volume or folder")}
                  </span>
                  <span />
                  <span className="run-col" id={`${cols}-target`}>
                    {t("run.volumes.target", "Path in container")}
                  </span>
                  <span className="run-col" id={`${cols}-readonly`}>
                    {t("run.volumes.readOnly", "Read-only")}
                  </span>
                  <span />
                  {mounts.map((row, i) => {
                    const problem = submitted || row.source || row.target ? mountProblem(row) : null;
                    const update = (patch: Partial<VolumeRow>) => setMounts((list) => list.map((m) => (m.id === row.id ? { ...m, ...patch } : m)));
                    const number = `${cols}-volume-${row.id}`;
                    return (
                      <div key={row.id} className="run-row-wrap">
                        <div className="run-row run-row-volume">
                          <span id={number} hidden>
                            {i + 1}
                          </span>
                          <Input
                            className="input mono"
                            aria-labelledby={`${cols}-source ${number}`}
                            placeholder={t("run.volumes.sourcePlaceholder", "Volume or folder…")}
                            list={volumeListId}
                            value={row.source}
                            onChange={(e) => update({ source: e.target.value })}
                            spellCheck={false}
                          />
                          <span className="subtle" aria-hidden="true">
                            →
                          </span>
                          <Input
                            className="input mono"
                            aria-labelledby={`${cols}-target ${number}`}
                            placeholder={onWindows ? String.raw`C:\data…` : "/data…"}
                            value={row.target}
                            onChange={(e) => update({ target: e.target.value })}
                            spellCheck={false}
                          />
                          <Checkbox className="checkbox" aria-labelledby={`${cols}-readonly ${number}`} isSelected={row.readOnly} onChange={(readOnly) => update({ readOnly })}>
                            {({ isSelected }) => (
                              <span className="checkbox-box" aria-hidden="true">
                                {isSelected && <Check size={12} strokeWidth={3} />}
                              </span>
                            )}
                          </Checkbox>
                          <IconButton
                            size="sm"
                            label={t("run.volumes.remove", "Remove volume {{number}}", { number: i + 1 })}
                            icon={X}
                            onPress={() => setMounts((list) => list.filter((m) => m.id !== row.id))}
                          />
                        </div>
                        {problem && <p className="field-error">{problem}</p>}
                      </div>
                    );
                  })}
                </div>
              )}
              <Button size="sm" variant="quiet" icon={Plus} onPress={() => setMounts((list) => [...list, { id: newId(), source: "", target: "", readOnly: false }])}>
                {t("run.volumes.add", "Add Volume")}
              </Button>
            </fieldset>
            )}

            {shown.has("secrets") && <SecretsField rows={secretRows} names={secretNames} submitted={submitted} onChange={setSecretRows} newRow={() => ({ id: newId(), name: "", env: false, target: null })} />}

            {shown.has("command") && (
            <TextField className="field" value={command} onChange={setCommand} name="command">
              <Label className="field-label">{t("run.command.label", "Command")}</Label>
              <Input className="input mono" placeholder={config?.Cmd?.length ? `${config.Cmd.join(" ")}…` : t("run.command.placeholder", "Arguments after the image…")} spellCheck={false} autoComplete="off" />
              <Text slot="description" className="field-description">
                {defaultCommand ? (
                  <T id="run.command.hintDefault" message="Leave empty to use the image's default: {{command}}" values={{ command: <span className="mono">{defaultCommand}</span> }} />
                ) : (
                  t("run.command.hint", "Leave empty to use the image's default command.")
                )}
              </Text>
            </TextField>
            )}

            {shown.has("limits") && (
            <fieldset className="run-section" data-section="limits">
              <legend className="field-label">{t("run.limits.label", "Limits")}</legend>
              <div className="run-row run-row-limits">
                <TextField className="field" value={cpus} onChange={setCpus} name="cpus" isDisabled={!!limitsUnsupported && !cpus}>
                  <Label className="field-label-sm">{t("run.limits.cpus", "CPUs")}</Label>
                  <Input className="input mono" inputMode="decimal" placeholder={t("run.limits.none", "No limit…")} />
                </TextField>
                <TextField className="field" value={memory} onChange={setMemory} name="memory" isDisabled={!!limitsUnsupported && !memory}>
                  <Label className="field-label-sm">{t("run.limits.memory", "Memory (MB)")}</Label>
                  <Input className="input mono" inputMode="numeric" placeholder={t("run.limits.none", "No limit…")} />
                </TextField>
              </div>
              {limitsUnsupported && <p className="field-description">{limitsUnsupported}</p>}
              {(submitted || cpus || memory) && limitProblem && <p className="field-error">{limitProblem}</p>}
            </fieldset>
            )}

            {shown.has("gpus") && <GpuField engine={engine} mode={gpuMode} chosen={gpuChosen} onMode={setGpuMode} onChosen={setGpuChosen} problem={submitted ? gpuProblem : null} />}

            {shown.has("devices") && (
              <DevicesField
                engine={engine}
                rows={deviceRows}
                onChange={setDeviceRows}
                newRow={(host) => ({ id: newId(), host, inside: "", permissions: null })}
                submitted={submitted}
              />
            )}

            {shown.has("isolation") && (
              <div className="field" data-section="isolation">
                <span className="field-label">{t("run.isolation.label", "Isolation")}</span>
                <Segmented<Isolation>
                  label={t("run.isolation.label", "Isolation")}
                  value={isolationChoice}
                  onChange={setIsolationChoice}
                  options={[
                    { id: "process", label: t("run.isolation.process", "Process") },
                    { id: "hyperv", label: "Hyper-V", isDisabled: windowsHost?.hyperv === false && isolationChoice !== "hyperv" },
                  ]}
                />
                <Text className="field-description">
                  {windowsHost?.hyperv === false
                    ? t(
                        "run.isolation.hypervOff",
                        "Process isolation shares this PC's kernel. Hyper-V isolation needs Hyper-V, which is off on this PC: Windows Containers' setup page turns it on.",
                      )
                    : t(
                        "run.isolation.hint",
                        "Process isolation shares this PC's kernel. Hyper-V isolation gives the container a small VM with the image's own kernel, so images built for older Windows run too.",
                      )}
                </Text>
                {isolationWarning && (
                  <p className="field-warning" role="status">
                    <TriangleExclamationPoint size={14} aria-hidden="true" />
                    <span>{isolationWarning}</span>
                  </p>
                )}
                {isolationProblem && <p className="field-error">{isolationProblem}</p>}
              </div>
            )}

            {shown.has("kernel") && (
              <div className="field" data-section="kernel">
                <span className="field-label">{t("run.kernel.label", "Kernel")}</span>
                <Segmented
                  label={t("run.kernel.label", "Kernel")}
                  value={runtime}
                  onChange={setRuntime}
                  options={[{ id: "", label: t("run.kernel.engine", "Engine's Own") }, ...isolating.map((r) => ({ id: r.name!, label: runtimeLabel(r.kind, r.name) }))]}
                />
                <Text className="field-description">{t("run.kernel.hint", "A runtime here gives the container its own kernel. Some images need features it doesn't have.")}</Text>
              </div>
            )}

            {shown.has("restart") && (
            <div className="field" data-section="restart">
              <span className="field-label" id="restart-label">
                {t("run.restart.label", "Restart")}
              </span>
              <Segmented<Restart>
                label={t("run.restart.policy", "Restart policy")}
                value={restart}
                onChange={setRestart}
                options={[
                  { id: "no", label: t("run.restart.no", "Never") },
                  { id: "on-failure", label: t("run.restart.onFailure", "On Failure") },
                  { id: "unless-stopped", label: t("run.restart.unlessStopped", "Unless Stopped") },
                  { id: "always", label: t("run.restart.always", "Always") },
                ]}
              />
            </div>
            )}
            </div>
            </DialogBody>

            <div className="dialog-actions">
              <p className="dialog-progress" role="status" aria-live="polite">
                {phase ? phaseText(t)[phase] : waiting ? t("run.pull.waiting", "Waiting for the pull to finish…") : ""}
              </p>
              <Button onPress={close} isDisabled={pending}>
                {t("run.cancel", "Cancel")}
              </Button>
              <Button type="submit" variant="primary" icon={edit ? Check : PlayIcon} isPending={pending || waiting} isDisabled={!!refusal}>
                {edit ? t("run.apply", "Apply Changes") : t("run.submit", "Run Container")}
              </Button>
            </div>
          </form>
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
