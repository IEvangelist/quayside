import { useQueryClient } from "@tanstack/react-query";
import { openUrl } from "@tauri-apps/plugin-opener";
import {
  AudioLines,
  Ban,
  Bluetooth,
  Cable,
  Camera,
  Check,
  Circle,
  CircleCheck,
  CircleDashed,
  Download,
  Ellipsis,
  EthernetPort,
  FlaskConical,
  HardDrive,
  Info,
  Keyboard,
  LoaderCircle,
  Network,
  RotateCw,
  Server,
  ShieldCheck,
  TriangleExclamationPoint,
  Unplug,
  Usb,
  type LucideIcon,
} from "lucide-react";
import { useMemo, useState } from "react";
import { Button as AriaButton, Checkbox, Dialog, Heading, Link, Modal, ModalOverlay } from "react-aria-components";
import { useNavigate } from "react-router";
import { CopyButton } from "../components/DetailLayout";
import { PageHeading } from "../components/PageHeading";
import { Section } from "../components/Section";
import { Snippet } from "../components/Snippet";
import { Lamp, type LampSpec } from "../components/status";
import { ActionMenu, Banner, Button, ConfirmDialog, type ConfirmOptions, DialogBody, EmptyState, IconButton, SkeletonRows } from "../components/ui";
import { SwitchControl } from "../components/pageControls";
import { useActivity, useJobs } from "../lib/activity";
import { engineNames, supportOf, toEngineError, type EngineKind } from "../lib/api";
import { useActiveKind, useEngine } from "../lib/engine";
import { useFeatures, type Feature } from "../lib/features";
import { formatBytes } from "../lib/format";
import { T, useT, type Translate } from "../lib/i18n";
import { platform } from "../lib/platform";
import { useContainers } from "../lib/queries";
import { restingIn, useResourceSaver } from "../lib/resourceSaver";
import {
  USB_KEY,
  USB_REFRESH,
  attachedKey,
  deviceFlag,
  idsOf,
  nodesOf,
  takesFromWindows,
  usbApi,
  useContainersDevices,
  useEngineDevices,
  useUsbDevices,
  usersOf,
  type DeviceKind,
  type DeviceNode,
  type DeviceUser,
  type EngineDevices,
  type UsbDevice,
  type UsbTool,
  type UsbView,
} from "../lib/usbDevices";
import { DocsButton } from "../components/DocsButton";

const KIND_ICONS: Record<DeviceKind, LucideIcon> = {
  serial: Cable,
  input: Keyboard,
  storage: HardDrive,
  camera: Camera,
  audio: AudioLines,
  network: EthernetPort,
  bluetooth: Bluetooth,
  other: Usb,
};

const autoOff = (t: Translate) => t("devices.autoOff", "Attach automatically turns off for it, or usbipd-win would attach it again.");

/** The usbipd-win install running, by its id: its title follows the language, so it can't be the key. */
let installJob: string | null = null;

/** A device's lamp: who has it, following the Lamp Rule (a shape and a word). */
export function deviceLamp(t: Translate, d: UsbDevice, users: DeviceUser[]): LampSpec {
  if (users.length) return { tone: "ok", label: t("devices.lamp.inUse", "In use by"), icon: CircleCheck };
  switch (d.state) {
    case "attached":
      return { tone: "ok", label: t("devices.lamp.attached", "Attached to WSL"), icon: Circle, filled: true };
    case "available":
      return { tone: "ok", label: t("devices.lamp.available", "Available"), icon: Circle, filled: true };
    case "shared":
      return { tone: "info", label: t("devices.lamp.shared", "Shared"), icon: CircleDashed };
    case "unplugged":
      return { tone: "idle", label: t("devices.lamp.unplugged", "Unplugged"), icon: Unplug };
    case "incompatible":
      return { tone: "warn", label: t("devices.lamp.incompatible", "Can't be shared"), icon: Ban };
    default:
      return { tone: "idle", label: t("devices.lamp.notShared", "Not shared"), icon: Circle };
  }
}

/** What an auto-attach loop is doing, in a sentence. */
function autoText(t: Translate, d: UsbDevice, engineName: string): string {
  switch (d.auto?.state) {
    case "on":
      return t("devices.auto.on", "Attaches whenever it's plugged in, while Quayside runs.");
    case "stopped":
      return d.auto.detail
        ? t("devices.auto.stoppedWhy", "Stopped: {{detail}}. It starts again with {{engine}}.", { detail: d.auto.detail.replace(/\.$/, ""), engine: engineName })
        : t("devices.auto.stopped", "Stopped. It starts again with {{engine}}.", { engine: engineName });
    default:
      return t("devices.auto.waiting", "Attaches automatically once Docker Engine or Podman runs in WSL.");
  }
}

/** Devices for containers, while the `usb-devices` flag is on; what it does while it's off. */
export function DevicesPage() {
  const t = useT();
  const features = useFeatures();
  const feature = features.data?.features.find((f) => f.id === "usb-devices");
  const on = !!feature?.active;
  const view = useUsbDevices({ live: true, enabled: on });
  const data = view.data;
  const devices = data?.devices ?? [];
  const plugged = devices.filter((d) => d.state !== "unplugged");
  const attached = devices.filter((d) => d.state === "attached").length;

  return (
    <div className="page devices-page">
      <header className="page-header">
        <div className="page-title">
          <PageHeading icon="devices">{t("devices.title", "Devices")}</PageHeading>
          {on && data && !data.unsupported && data.tool?.installed !== false && (
            <span className="page-meta">
              {attached > 0
                ? t("devices.countAttached", { one: "{{count}} device · {{attached}} attached to WSL", other: "{{count}} devices · {{attached}} attached to WSL" }, { count: plugged.length, attached })
                : t("devices.count", { one: "{{count}} device", other: "{{count}} devices" }, { count: plugged.length })}
            </span>
          )}
        </div>
        <div className="header-actions">
          <DocsButton />
          {on && <IconButton icon={RotateCw} label={t("devices.readDevicesAgain", "Read Devices Again")} tooltip={t("devices.readDevicesAgain", "Read Devices Again")} onPress={() => void view.refetch()} isDisabled={view.isFetching} />}
        </div>
      </header>
      {!features.data ? (
        <SkeletonRows label={t("devices.loadingDevices", "Loading devices")} />
      ) : !on ? (
        <DevicesOff feature={feature} />
      ) : view.isPending ? (
        <SkeletonRows label={t("devices.readingUsbDevices", "Reading USB devices")} />
      ) : view.isError || !data ? (
        <Banner tone="danger" icon={TriangleExclamationPoint} title={t("devices.couldntReadUsbDevices", "Couldn't read USB devices")} actions={<Button onPress={() => void view.refetch()}>{t("devices.tryAgain", "Try Again")}</Button>}>
          {toEngineError(view.error).message}
        </Banner>
      ) : (
        <DevicesOn view={data} />
      )}
    </div>
  );
}

/** What the page says while the flag is off, locked off, or can't run here. */
function DevicesOff({ feature }: { feature: Feature | undefined }) {
  const t = useT();
  const navigate = useNavigate();
  const locked = feature?.lock?.by === "policy" && feature.lock.rule !== "on";
  const mac = platform === "macos";
  const unavailable = mac
    ? t("devices.devicesOff.mac", "Docker and Podman run containers in a Linux VM on a Mac, as Apple's containers do, and none of those VMs can reach this Mac's USB devices.")
    : feature && !feature.available
      ? `${feature.reason}.`
      : null;
  const title = locked ? t("devices.devicesOff.organizationTurnedOffUsb", "Your organization turned off USB devices") : unavailable ? t("devices.devicesOff.containersHereCantHave", "Containers here can't have USB devices") : t("devices.devicesOff.usbDevicesOff", "USB devices is off");
  return (
    <EmptyState
      art={<Usb size={22} aria-hidden="true" />}
      title={title}
      actions={
        !locked &&
        !unavailable && (
          <Button variant="primary" icon={FlaskConical} onPress={() => navigate("/settings?section=labs&confirm=usb-devices")}>
            {t("devices.devicesOff.turnOnLabs", "Turn On in Labs")}
          </Button>
        )
      }
    >
      {locked
        ? t("devices.devicesOff.organizationsPolicyManagesCant", "Your organization's policy manages it, so it can't be turned on here.")
        : (unavailable ??
          (platform === "windows"
            ? t("devices.devicesOff.turnedOnQuaysideShares", "Turned on, Quayside shares the USB devices you choose with WSL through usbipd-win, so containers on Docker Engine and Podman can have them, and lists each device's path for the Run dialog.")
            : t("devices.devicesOff.turnedOnQuaysideLists", "Turned on, Quayside lists this computer's USB devices and serial ports with their paths, and the Run dialog gives them to containers.")))}
    </EmptyState>
  );
}

function DevicesOn({ view }: { view: UsbView }) {
  const t = useT();
  const client = useQueryClient();
  const navigate = useNavigate();
  const { notify, runTask } = useActivity();
  const engine = useActiveKind();
  const { activeInfo } = useEngine();
  const saver = useResourceSaver();
  const resting = restingIn(saver.data, engine);
  const containers = useContainers();
  const windows = view.platform === "windows";
  const tool = view.tool;
  const ready = !view.unsupported && (!windows || (!!tool?.installed && !tool.outdated));
  const support = supportOf(activeInfo, "devices.usb");
  const engineOk = support?.support !== "unsupported";
  const key = attachedKey(view);
  // WSL has no USB bus until something is attached, so there's nothing to look for before then.
  const engineDevices = useEngineDevices(engine, key, ready && engineOk && !resting && key !== "");
  const running = useMemo(() => (containers.data ?? []).filter((c) => c.state === "running"), [containers.data]);
  const names = useMemo(() => new Map(running.map((c) => [c.id, c.name])), [running]);
  const mappings = useContainersDevices(
    engine,
    running.map((c) => c.id),
    ready && engineOk && !resting && key !== "",
  );
  const [busy, setBusy] = useState<string | null>(null);
  const [sharing, setSharing] = useState<UsbDevice | null>(null);
  const [confirm, setConfirm] = useState<{ options: ConfirmOptions; run: () => void } | null>(null);
  const through: EngineKind | null = engine === "docker" || engine === "podman" ? engine : null;
  const engineName = engineNames[engine];

  /** `failed` and `done` are whole sentences that name the device. */
  const act = async (d: UsbDevice, failed: string, work: () => Promise<UsbView>, done: string) => {
    setBusy(d.id);
    try {
      client.setQueryData(USB_KEY, await work());
      void client.invalidateQueries({ queryKey: [engine, "usb"] });
      notify({ tone: "ok", title: done }, "success");
    } catch (e) {
      const error = toEngineError(e);
      if (error.code === "cancelled") notify({ tone: "info", title: t("devices.devicesOn.nothingChanged", "Nothing changed"), description: t("devices.devicesOn.windowsDidntGetAdministrator", "Windows didn't get administrator rights.") }, "info");
      else notify({ tone: "danger", title: failed, description: error.message }, "failure");
    } finally {
      setBusy(null);
    }
  };

  const attach = (d: UsbDevice) => {
    const run = () => void act(d, t("devices.devicesOn.couldntAttach", "Couldn't attach {{name}}", { name: d.name }), () => usbApi.attach(through, d.busId!), t("devices.devicesOn.attachedWsl", "Attached {{name}} to WSL", { name: d.name }));
    const loses = takesFromWindows(d);
    if (!loses) return run();
    setConfirm({ options: { title: t("devices.devicesOn.attachWsl", "Attach {{name}} to WSL?", { name: d.name }), body: loses, confirmLabel: t("devices.devicesOn.attach", "Attach"), tone: "primary" }, run });
  };
  const detach = (d: UsbDevice, users: DeviceUser[]) => {
    const run = () => void act(d, t("devices.devicesOn.couldntDetach", "Couldn't detach {{name}}", { name: d.name }), () => usbApi.detach(d.busId!), t("devices.devicesOn.backWindows", "{{name}} is back with Windows", { name: d.name }));
    const who = users.map((u) => u.name).join(", ");
    const notes = [
      users.length ? t("devices.devicesOn.usersLoseIt", { one: "{{who}} uses it, and loses it until it's attached again.", other: "{{who}} use it, and loses it until it's attached again." }, { count: users.length, who }) : null,
      d.auto ? autoOff(t) : null,
    ].filter(Boolean);
    if (!notes.length) return run();
    setConfirm({ options: { title: t("devices.devicesOn.detachTitle", "Detach {{name}}?", { name: d.name }), body: notes.join(" "), confirmLabel: t("devices.devicesOn.detach", "Detach") }, run });
  };
  const unshare = (d: UsbDevice) =>
    setConfirm({
      options: {
        title: t("devices.devicesOn.stopSharingTitle", "Stop sharing {{name}}?", { name: d.name }),
        body: [
          t("devices.devicesOn.unshareAdmin", "Windows asks for administrator rights."),
          d.state === "attached" ? t("devices.devicesOn.unshareDetaches", "It's detached from WSL first, and containers using it lose it.") : null,
          d.auto ? autoOff(t) : null,
          d.forced ? t("devices.devicesOn.unshareAfterRestart", "Windows can use it again after a restart.") : t("devices.devicesOn.unshareAgain", "Windows can use it again."),
        ]
          .filter(Boolean)
          .join(" "),
        confirmLabel: t("devices.devicesOn.stopSharing", "Stop Sharing"),
      },
      run: () => void act(d, t("devices.devicesOn.couldntStopSharing", "Couldn't stop sharing {{name}}", { name: d.name }), () => usbApi.unshare(d), t("devices.devicesOn.stoppedSharing", "Stopped sharing {{name}}", { name: d.name })),
    });
  const setAuto = (d: UsbDevice, on: boolean) =>
    void act(d, on ? t("devices.devicesOn.couldntAttachAutomatically", "Couldn't attach automatically {{name}}", { name: d.name }) : t("devices.devicesOn.couldntStopAttaching", "Couldn't stop attaching {{name}}", { name: d.name }), () => usbApi.autoAttach(through, d.id, on), on ? t("devices.devicesOn.attachesAutomatically", "{{name}} attaches automatically", { name: d.name }) : t("devices.devicesOn.noLongerAttachesAutomatically", "{{name}} no longer attaches automatically", { name: d.name }));

  const installing = useJobs((jobs) => jobs.find((j) => j.id === installJob && j.status === "running"));
  const install = (method: "winget" | "msi") =>
    runTask(
      engine,
      t("devices.install.task", "Install usbipd-win"),
      (jobId, onOutput) => {
        installJob = jobId;
        return usbApi.install(method, jobId, onOutput).then((next) => client.setQueryData(USB_KEY, next));
      },
      {
      title: t("devices.install.done", "Installed usbipd-win"),
      invalidate: [],
      after: () => void client.invalidateQueries({ queryKey: USB_KEY }),
    });

  if (view.unsupported) {
    return (
      <EmptyState art={<Usb size={22} aria-hidden="true" />} title={t("devices.devicesOn.containersHereCantHave", "Containers here can't have USB devices")}>
        {view.unsupported}
      </EmptyState>
    );
  }

  const vm = engineDevices.data?.devices;
  const plugged = view.devices.filter((d) => d.state !== "unplugged");
  const unplugged = view.devices.filter((d) => d.state === "unplugged");
  const row = (d: UsbDevice) => {
    const nodes = nodesOf(d, vm);
    const users = usersOf(nodes, mappings.data, names);
    return (
      <DeviceRow
        key={d.id}
        d={d}
        nodes={nodes}
        users={users}
        windows={windows}
        busy={busy === d.id}
        engineName={engineName}
        onShare={() => setSharing(d)}
        onAttach={() => attach(d)}
        onDetach={() => detach(d, users)}
        onUnshare={() => unshare(d)}
        onAuto={(on) => setAuto(d, on)}
      />
    );
  };

  return (
    <>
      {windows && tool && !tool.installed && <Setup tool={tool} installing={installing?.output.at(-1) ?? (installing ? t("devices.devicesOn.starting", "Starting…") : null)} onInstall={install} />}
      {windows && tool?.installed && tool.outdated && (
        <Banner
          tone="warn"
          icon={TriangleExclamationPoint}
          title={
            tool.version
              ? t("devices.devicesOn.usbipdOlder", "usbipd-win {{version}} is older than {{minimum}}", { version: tool.version, minimum: tool.minimum })
              : t("devices.devicesOn.usbipdOlderUnknown", "usbipd-win is older than {{minimum}}", { minimum: tool.minimum })
          }
          actions={
            <Button isPending={!!installing} onPress={() => install(tool.install.winget ? "winget" : "msi")}>
              {t("devices.devicesOn.updateUsbipdWin", "Update usbipd-win")}
            </Button>
          }
        >
          {t("devices.devicesOn.versionChangedHowDevices", "Version {{minimum}} changed how devices attach to WSL, so Quayside drives {{minimum}} and later. Updating keeps the devices you shared.", { minimum: tool.minimum })}
        </Banner>
      )}
      {view.error && (
        <Banner
          tone="danger"
          icon={TriangleExclamationPoint}
          title={windows ? t("devices.devicesOn.usbipdWinDidntList", "usbipd-win didn't list devices") : t("devices.devicesOn.couldntReadComputersUsb", "Couldn't read this computer's USB devices")}
          actions={<Button onPress={() => void client.invalidateQueries({ queryKey: USB_KEY })}>{t("devices.devicesOn.tryAgain", "Try Again")}</Button>}
        >
          {view.error}
        </Banner>
      )}
      {ready && !view.error && (
        <>
          <EngineLine
            engine={engine}
            support={support?.support === "unsupported" ? support.reason : null}
            devices={engineDevices.data}
            looking={engineDevices.isFetching}
            resting={resting}
            saverOn={!!saver.data?.on}
            attached={view.devices.some((d) => d.state === "attached")}
            windows={windows}
            onSwitch={() => navigate("/settings?section=engines")}
          />
          {plugged.length === 0 ? (
            <EmptyState art={<Usb size={22} aria-hidden="true" />} title={t("devices.devicesOn.noUsbDevicesPlugged", "No USB devices are plugged in")}>
              {t("devices.devicesOn.plugOneShowsHere", "Plug one in and it shows here within a few seconds.")}
            </EmptyState>
          ) : (
            <ul className="device-rows" aria-label={t("devices.devicesOn.usbDevices", "USB devices")}>
              {plugged.map(row)}
            </ul>
          )}
          {unplugged.length > 0 && (
            <Section id="devices-unplugged" title={t("devices.devicesOn.sharedNotPlugged", "Shared, not plugged in")} count={String(unplugged.length)} defaultCollapsed={false}>
              <ul className="device-rows" aria-label={t("devices.devicesOn.sharedDevicesArentPlugged", "Shared devices that aren't plugged in")}>
                {unplugged.map(row)}
              </ul>
            </Section>
          )}
          <p className="subtle devices-foot" role="note">
            <Info size={14} aria-hidden="true" />
            {windows
              ? t("devices.devicesOn.readsUsbipdOnChange", "Quayside reads usbipd-win as soon as a device is plugged in or removed, and every {{seconds}} seconds while this page shows. Nothing reads it otherwise. The last read took {{ms}} ms.", { seconds: USB_REFRESH / 1000, ms: view.readMs })
              : t("devices.devicesOn.readsSysOnChange", "Quayside reads /sys as soon as a device is plugged in or removed, and every {{seconds}} seconds while this page shows. Nothing reads it otherwise. The last read took {{ms}} ms.", { seconds: USB_REFRESH / 1000, ms: view.readMs })}
          </p>
        </>
      )}
      {sharing && (
        <ShareDialog
          device={sharing}
          onClose={() => setSharing(null)}
          onShare={(force) => void act(sharing, t("devices.devicesOn.couldntShare", "Couldn't share {{name}}", { name: sharing.name }), () => usbApi.share(sharing.busId!, force), t("devices.devicesOn.shared", "Shared {{name}}", { name: sharing.name }))}
        />
      )}
      <ConfirmDialog isOpen={!!confirm} onOpenChange={(open) => !open && setConfirm(null)} options={confirm?.options ?? null} onConfirm={() => confirm?.run()} />
    </>
  );
}

/** Where the devices go: the engine's VM, and why not when the engine can't take them. */
function EngineLine({
  engine,
  support,
  devices,
  looking,
  resting,
  saverOn,
  attached,
  windows,
  onSwitch,
}: {
  engine: EngineKind;
  support: string | null;
  devices: EngineDevices | undefined;
  looking: boolean;
  resting: boolean;
  saverOn: boolean;
  attached: boolean;
  windows: boolean;
  onSwitch: () => void;
}) {
  const t = useT();
  const name = engineNames[engine];
  if (support) {
    return (
      <Banner tone="warn" icon={Ban} title={support} actions={<Button onPress={onSwitch}>{t("devices.engineLine.chooseAnotherEngine", "Choose Another Engine")}</Button>}>
        {windows ? t("devices.engineLine.canStillShareAttach", "You can still share and attach devices; WSL distros can use them, and Docker Engine or Podman can give them to containers.") : null}
      </Banner>
    );
  }
  const place = devices?.place;
  const text = resting
    ? t("devices.engineLine.restingAttachingDeviceWakes", "{{name}} is resting. Attaching a device wakes it.", { name })
    : windows
      ? place
        ? t("devices.engineLine.getThrough", "Containers on {{name}} get the devices you attach to WSL, through {{place}}.", { name, place })
        : t("devices.engineLine.get", "Containers on {{name}} get the devices you attach to WSL.", { name })
      : t("devices.engineLine.containersOnCanHave", "Containers on {{name}} can have these devices as they are.", { name });
  return (
    <div className="devices-engine" role="note">
      <Lamp spec={resting ? { tone: "idle", label: t("devices.engineLine.resting", "Resting"), icon: Circle } : { tone: "ok", label: name, icon: Circle, filled: true }} hideLabel={!resting} />
      <span className="devices-engine-text">
        {text}
        {looking && <span className="subtle"> {t("devices.engineLine.lookingTheirPaths", "Looking for their paths…")}</span>}
        {devices?.reason && <span className="devices-engine-note">{devices.reason}</span>}
        {windows && attached && saverOn && !resting && <span className="devices-engine-note">{t("devices.engineLine.resourceSaverKeepsAwake", "Resource saver keeps {{name}} awake while a device is attached, since resting would detach it.", { name })}</span>}
      </span>
    </div>
  );
}

function DeviceRow({
  d,
  nodes,
  users,
  windows,
  busy,
  engineName,
  onShare,
  onAttach,
  onDetach,
  onUnshare,
  onAuto,
}: {
  d: UsbDevice;
  nodes: DeviceNode[];
  users: DeviceUser[];
  windows: boolean;
  busy: boolean;
  engineName: string;
  onShare: () => void;
  onAttach: () => void;
  onDetach: () => void;
  onUnshare: () => void;
  onAuto: (on: boolean) => void;
}) {
  const t = useT();
  const Icon = KIND_ICONS[d.kind] ?? Usb;
  const ids = idsOf(d);
  const lamp = deviceLamp(t, d, users);
  const shared = d.state === "shared" || d.state === "attached" || d.state === "unplugged";
  const canAuto = windows && shared && (d.busId != null || d.auto != null);
  const menu = windows && shared && (d.busId != null || d.guid != null) ? [{ id: "unshare", label: t("devices.deviceRow.stopSharing", "Stop Sharing…"), icon: Ban, danger: true }] : [];
  return (
    <li className="device-row" data-state={d.state}>
      <span className="fact-icon" aria-hidden="true">
        <Icon size={16} />
      </span>
      <div className="device-text">
        <span className="device-name" title={d.name}>
          {d.name}
        </span>
        <span className="device-meta">
          {ids && <span className="mono">{ids}</span>}
          {d.busId && <span>{windows ? t("devices.deviceRow.bus", "Bus {{id}}", { id: d.busId }) : t("devices.deviceRow.port", "Port {{id}}", { id: d.busId })}</span>}
          {d.serial && (
            <span>
              <T id="devices.deviceRow.serial" message="Serial {{serial}}" values={{ serial: <span className="mono">{d.serial}</span> }} />
            </span>
          )}
        </span>
        {nodes.length > 0 && (
          <ul className="device-paths" aria-label={t("devices.deviceRow.paths", "Paths for {{name}}", { name: d.name })}>
            {nodes.map((n) => (
              <li key={n.path} className="device-path">
                <span className="device-path-kind">{n.kind === "serial" ? t("devices.deviceRow.serialPort", "Serial port") : t("devices.deviceRow.device", "Device")}</span>
                <code className="mono" title={n.byId ?? undefined}>
                  {n.path}
                </code>
                <CopyButton value={deviceFlag(n.path)} label={t("devices.deviceRow.copyFlag", "Copy {{flag}}", { flag: `--device ${n.path}` })} />
              </li>
            ))}
          </ul>
        )}
        {d.state === "attached" && nodes.length === 0 && <span className="device-note">{t("devices.deviceRow.pathInWsl", "Its path in WSL shows once Quayside has looked where {{engine}} runs.", { engine: engineName })}</span>}
        {d.forced && <span className="device-note">{t("devices.deviceRow.sharedForceWindowsCant", "Shared with Force: Windows can't use it until you stop sharing it and restart Windows.")}</span>}
        {d.state === "incompatible" && <span className="device-note">{t("devices.deviceRow.usbipdWinCantShare", "usbipd-win can't share devices on this hub. Plug it into a port on the computer itself.")}</span>}
        {d.auto && <span className="device-note">{autoText(t, d, engineName)}</span>}
      </div>
      <span className="device-lamp">
        <Lamp spec={lamp} />
        {users.length > 0 && (
          <span className="device-users">
            {users.map((u, i) => (
              <span key={u.id}>
                {i > 0 && ", "}
                <Link className="link mono" href={`/containers/${encodeURIComponent(u.id)}`}>
                  {u.name}
                </Link>
              </span>
            ))}
          </span>
        )}
      </span>
      <div className="device-actions">
        {canAuto && (
          <span className="device-auto">
            <span aria-hidden="true">{t("devices.deviceRow.autoLabel", "Attach automatically")}</span>
            <SwitchControl label={t("devices.deviceRow.autoSwitch", "Attach automatically: {{name}}", { name: d.name })} isSelected={d.auto != null} isDisabled={busy} onChange={onAuto} />
          </span>
        )}
        {windows && d.state === "notShared" && (
          <Button size="sm" icon={ShieldCheck} isPending={busy} onPress={onShare}>
            {t("devices.deviceRow.share", "Share…")}
          </Button>
        )}
        {windows && d.state === "shared" && (
          <Button size="sm" icon={Usb} isPending={busy} onPress={onAttach}>
            {t("devices.deviceRow.attach", "Attach")}
          </Button>
        )}
        {windows && d.state === "attached" && (
          <Button size="sm" icon={Unplug} isPending={busy} onPress={onDetach}>
            {t("devices.deviceRow.detach", "Detach")}
          </Button>
        )}
        {menu.length > 0 && (
          <ActionMenu
            label={t("devices.deviceRow.more", "More for {{name}}", { name: d.name })}
            actions={menu}
            onAction={(id) => id === "unshare" && onUnshare()}
            trigger={
              <AriaButton className="btn btn-icon btn-quiet btn-sm" aria-label={t("devices.deviceRow.moreActions", "More actions for {{name}}", { name: d.name })} isDisabled={busy}>
                <Ellipsis size={16} aria-hidden="true" />
              </AriaButton>
            }
          />
        )}
      </div>
    </li>
  );
}

/** Sharing asks for administrator rights, so it says what happens first: the approval card. */
function ShareDialog({ device, onClose, onShare }: { device: UsbDevice; onClose: () => void; onShare: (force: boolean) => void }) {
  const t = useT();
  const [force, setForce] = useState(false);
  const loses = takesFromWindows(device);
  return (
    <ModalOverlay className="modal-overlay" isOpen onOpenChange={(open) => !open && onClose()} isDismissable>
      <Modal className="modal">
        <Dialog className="dialog">
          {({ close }) => (
            <>
              <Heading slot="title" className="dialog-title">
                {t("devices.shareDialog.title", "Share {{name}}?", { name: device.name })}
              </Heading>
              <DialogBody className="device-share">
                <ul className="labs-effects" aria-label={t("devices.shareDialog.whatSharingChanges", "What sharing changes")}>
                  <li>
                    <ShieldCheck size={16} aria-hidden="true" />
                    {t("devices.shareDialog.windowsAsksAdministratorRights", "Windows asks for administrator rights, once for this device.")}
                  </li>
                  <li>
                    <Usb size={16} aria-hidden="true" />
                    {t("devices.shareDialog.staysWindowsUntilAttach", "It stays with Windows until you attach it to WSL.")}
                  </li>
                  <li>
                    <Network size={16} aria-hidden="true" />
                    {t("devices.shareDialog.otherComputersOnLocal", "Other computers on your local network can attach it too, through the firewall rule usbipd-win adds.")}
                  </li>
                </ul>
                {loses && (
                  <Banner tone="warn" icon={TriangleExclamationPoint} title={t("devices.shareDialog.windowsLosesWhileAttached", "Windows loses it while it's attached")} quiet>
                    {loses}
                  </Banner>
                )}
                <Checkbox className="checkbox" isSelected={force} onChange={setForce}>
                  {({ isSelected }) => (
                    <>
                      <span className="checkbox-box" aria-hidden="true">
                        {isSelected && <Check size={12} strokeWidth={3} />}
                      </span>
                      {t("devices.shareDialog.force", "Share with Force")}
                    </>
                  )}
                </Checkbox>
                <p className="field-description">{t("devices.shareDialog.deviceWindowsWontLet", "For a device Windows won't let go of. Windows can't use it at all until you stop sharing it and restart Windows.")}</p>
                {/* i18n-ignore: a command */}
                <Snippet text={`usbipd bind --busid ${device.busId}${force ? " --force" : ""}`} label={t("devices.shareDialog.commandQuaysideRuns", "The command Quayside runs")} lang="powershell" />
              </DialogBody>
              <div className="dialog-actions">
                <Button autoFocus onPress={close}>
                  {t("devices.shareDialog.cancel", "Cancel")}
                </Button>
                <Button
                  variant="primary"
                  icon={ShieldCheck}
                  onPress={() => {
                    onShare(force);
                    close();
                  }}
                >
                  {t("devices.shareDialog.share", "Share")}
                </Button>
              </div>
            </>
          )}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

/** Windows without usbipd-win: what it takes, what installing changes, then Install. */
function Setup({ tool, installing, onInstall }: { tool: UsbTool; installing: string | null; onInstall: (method: "winget" | "msi") => void }) {
  const t = useT();
  const plan = tool.install;
  const size = formatBytes(plan.bytes);
  return (
    <section className="devices-setup" aria-labelledby="devices-setup-title">
      <h2 id="devices-setup-title" className="devices-setup-title">
        {t("devices.setup.shareUsbDevicesWsl", "Share USB devices with WSL")}
      </h2>
      <p className="devices-setup-lead">
        <T id="devices.setup.usbipdWinHandsUsb" message="usbipd-win hands a USB device from Windows to WSL, where Docker Engine and Podman give it to containers. Microsoft's guide to {{#link}}connecting USB devices to WSL{{/link}} uses it too." values={{ link: (text) => <Link className="link" onPress={() => void openUrl("https://learn.microsoft.com/windows/wsl/connect-usb")}>{text}</Link> }} />
      </p>
      <ol className="gpu-checklist devices-steps" aria-label={t("devices.setup.steps", "Steps")}>
        <li className="gpu-checklist-item">
          <Lamp spec={installing ? { tone: "info", label: t("devices.setup.installing", "Installing"), icon: LoaderCircle, spin: true } : { tone: "idle", label: t("devices.setup.todo", "To do"), icon: CircleDashed }} hideLabel />
          <span className="gpu-checklist-text">
            <span className="gpu-checklist-title">{t("devices.setup.installUsbipdWin", "Install usbipd-win")}</span>
            <span className="subtle">{installing ?? t("devices.setup.onceHereWindowsAsks", "Once, here. Windows asks for administrator rights.")}</span>
          </span>
        </li>
        <li className="gpu-checklist-item">
          <Lamp spec={{ tone: "idle", label: t("devices.setup.todo", "To do"), icon: CircleDashed }} hideLabel />
          <span className="gpu-checklist-text">
            <span className="gpu-checklist-title">{t("devices.setup.shareDevice", "Share a device")}</span>
            <span className="subtle">{t("devices.setup.onceEachDeviceAdministrator", "Once for each device, with administrator rights. Sharing lasts until you stop it.")}</span>
          </span>
        </li>
        <li className="gpu-checklist-item">
          <Lamp spec={{ tone: "idle", label: t("devices.setup.todo", "To do"), icon: CircleDashed }} hideLabel />
          <span className="gpu-checklist-text">
            <span className="gpu-checklist-title">{t("devices.setup.attachWsl", "Attach it to WSL")}</span>
            <span className="subtle">{t("devices.setup.noAdministratorRightsContainers", "No administrator rights. Containers then find it at a path like /dev/ttyUSB0.")}</span>
          </span>
        </li>
      </ol>
      <div className="devices-change">
        <p className="devices-change-title">{t("devices.setup.whatInstallingChanges", "What installing changes")}</p>
        <ul className="labs-effects">
          <li>
            <Download size={16} aria-hidden="true" />
            {plan.winget ? t("devices.setup.wingetDownloadsUsbipdWin", "winget downloads usbipd-win from its community repository and checks its hash") : t("devices.setup.downloadsUsbipdWinGithub", "Downloads usbipd-win {{version}} from GitHub ({{size}}) and checks it against its SHA-256", { version: plan.version, size })}
          </li>
          <li>
            <ShieldCheck size={16} aria-hidden="true" />
            {t("devices.setup.windowsAsksAdministratorRights", "Windows asks for administrator rights to install it")}
          </li>
          <li>
            <Server size={16} aria-hidden="true" />
            {t("devices.setup.addsUsbipdServiceWhich", "Adds the usbipd service, which starts with Windows and shares only the devices you choose")}
          </li>
          <li>
            <Network size={16} aria-hidden="true" />
            {t("devices.setup.addsWindowsFirewallRule", "Adds a Windows Firewall rule that lets your local network reach it on TCP port 3240")}
          </li>
        </ul>
        <Snippet text={plan.commands.join("\n")} label={t("devices.setup.commandQuaysideRuns", "The command Quayside runs")} lang="powershell" />
      </div>
      <div className="devices-setup-actions">
        {plan.winget && (
          <Button variant="quiet" isDisabled={!!installing} onPress={() => onInstall("msi")}>
            {t("devices.setup.useInstaller", "Use the Installer ({{size}})", { size })}
          </Button>
        )}
        <Button variant="primary" icon={Download} isPending={!!installing} onPress={() => onInstall(plan.winget ? "winget" : "msi")}>
          {plan.winget ? t("devices.setup.installWinget", "Install with winget") : t("devices.setup.downloadInstall", "Download and Install ({{size}})", { size })}
        </Button>
      </div>
    </section>
  );
}
