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
import { ActionMenu, Banner, Button, ConfirmDialog, EmptyState, IconButton, SkeletonRows, SwitchControl, type ConfirmOptions } from "../components/ui";
import { useActivity } from "../lib/activity";
import { engineNames, supportOf, toEngineError, type EngineKind } from "../lib/api";
import { useActiveKind, useEngine } from "../lib/engine";
import { useFeatures, type Feature } from "../lib/features";
import { formatBytes, pluralize } from "../lib/format";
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

const MAC_TEXT = "Docker and Podman run containers in a Linux VM on a Mac, as Apple's containers do, and none of those VMs can reach this Mac's USB devices.";
const AUTO_OFF = "Attach automatically turns off for it, or usbipd-win would attach it again.";

/** A device's lamp: who has it, following the Lamp Rule (a shape and a word). */
export function deviceLamp(d: UsbDevice, users: DeviceUser[]): LampSpec {
  if (users.length) return { tone: "ok", label: "In use by", icon: CircleCheck };
  switch (d.state) {
    case "attached":
      return { tone: "ok", label: "Attached to WSL", icon: Circle, filled: true };
    case "available":
      return { tone: "ok", label: "Available", icon: Circle, filled: true };
    case "shared":
      return { tone: "info", label: "Shared", icon: CircleDashed };
    case "unplugged":
      return { tone: "idle", label: "Unplugged", icon: Unplug };
    case "incompatible":
      return { tone: "warn", label: "Can't be shared", icon: Ban };
    default:
      return { tone: "idle", label: "Not shared", icon: Circle };
  }
}

/** What an auto-attach loop is doing, in a sentence. */
function autoText(d: UsbDevice, engineName: string): string {
  switch (d.auto?.state) {
    case "on":
      return "Attaches whenever it's plugged in, while Quayside runs.";
    case "stopped":
      return `Stopped${d.auto.detail ? `: ${d.auto.detail.replace(/\.$/, "")}` : ""}. It starts again with ${engineName}.`;
    default:
      return `Attaches automatically once Docker Engine or Podman runs in WSL.`;
  }
}

/** Devices for containers, while the `usb-devices` flag is on; what it does while it's off. */
export function DevicesPage() {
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
          <PageHeading>Devices</PageHeading>
          {on && data && !data.unsupported && data.tool?.installed !== false && (
            <span className="page-meta">
              {pluralize(plugged.length, "device")}
              {attached > 0 ? ` · ${attached} attached to WSL` : ""}
            </span>
          )}
        </div>
        {on && (
          <div className="header-actions">
            <IconButton icon={RotateCw} label="Read Devices Again" tooltip="Read Devices Again" onPress={() => void view.refetch()} isDisabled={view.isFetching} />
          </div>
        )}
      </header>
      {!features.data ? (
        <SkeletonRows label="Loading devices" />
      ) : !on ? (
        <DevicesOff feature={feature} />
      ) : view.isPending ? (
        <SkeletonRows label="Reading USB devices" />
      ) : view.isError || !data ? (
        <Banner tone="danger" icon={TriangleExclamationPoint} title="Couldn't read USB devices" actions={<Button onPress={() => void view.refetch()}>Try Again</Button>}>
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
  const navigate = useNavigate();
  const locked = feature?.lock?.by === "policy" && feature.lock.rule !== "on";
  const mac = platform === "macos";
  const unavailable = mac ? MAC_TEXT : feature && !feature.available ? `${feature.reason}.` : null;
  const title = locked ? "Your organization turned off USB devices" : unavailable ? "Containers here can't have USB devices" : "USB devices is off";
  return (
    <EmptyState
      art={<Usb size={22} aria-hidden="true" />}
      title={title}
      actions={
        !locked &&
        !unavailable && (
          <Button variant="primary" icon={FlaskConical} onPress={() => navigate("/settings?section=labs&confirm=usb-devices")}>
            Turn On in Labs
          </Button>
        )
      }
    >
      {locked
        ? "Your organization's policy manages it, so it can't be turned on here."
        : (unavailable ??
          (platform === "windows"
            ? "Turned on, Quayside shares the USB devices you choose with WSL through usbipd-win, so containers on Docker Engine and Podman can have them, and lists each device's path for the Run dialog."
            : "Turned on, Quayside lists this computer's USB devices and serial ports with their paths, and the Run dialog gives them to containers."))}
    </EmptyState>
  );
}

function DevicesOn({ view }: { view: UsbView }) {
  const client = useQueryClient();
  const navigate = useNavigate();
  const { notify, runTask, jobs } = useActivity();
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

  const act = async (d: UsbDevice, failed: string, work: () => Promise<UsbView>, done: string) => {
    setBusy(d.id);
    try {
      client.setQueryData(USB_KEY, await work());
      void client.invalidateQueries({ queryKey: [engine, "usb"] });
      notify({ tone: "ok", title: done }, "success");
    } catch (e) {
      const error = toEngineError(e);
      if (error.code === "cancelled") notify({ tone: "info", title: "Nothing changed", description: "Windows didn't get administrator rights." }, "info");
      else notify({ tone: "danger", title: `${failed} ${d.name}`, description: error.message }, "failure");
    } finally {
      setBusy(null);
    }
  };

  const attach = (d: UsbDevice) => {
    const run = () => void act(d, "Couldn't attach", () => usbApi.attach(through, d.busId!), `Attached ${d.name} to WSL`);
    const loses = takesFromWindows(d);
    if (!loses) return run();
    setConfirm({ options: { title: `Attach ${d.name} to WSL?`, body: loses, confirmLabel: "Attach", tone: "primary" }, run });
  };
  const detach = (d: UsbDevice, users: DeviceUser[]) => {
    const run = () => void act(d, "Couldn't detach", () => usbApi.detach(d.busId!), `${d.name} is back with Windows`);
    const who = users.map((u) => u.name).join(", ");
    const notes = [users.length ? `${who} ${users.length === 1 ? "uses" : "use"} it, and loses it until it's attached again.` : null, d.auto ? AUTO_OFF : null].filter(Boolean);
    if (!notes.length) return run();
    setConfirm({ options: { title: `Detach ${d.name}?`, body: notes.join(" "), confirmLabel: "Detach" }, run });
  };
  const unshare = (d: UsbDevice) =>
    setConfirm({
      options: {
        title: `Stop sharing ${d.name}?`,
        body: `Windows asks for administrator rights. ${d.state === "attached" ? "It's detached from WSL first, and containers using it lose it. " : ""}${d.auto ? `${AUTO_OFF} ` : ""}${d.forced ? "Windows can use it again after a restart." : "Windows can use it again."}`,
        confirmLabel: "Stop Sharing",
      },
      run: () => void act(d, "Couldn't stop sharing", () => usbApi.unshare(d), `Stopped sharing ${d.name}`),
    });
  const setAuto = (d: UsbDevice, on: boolean) =>
    void act(d, on ? "Couldn't attach automatically" : "Couldn't stop attaching", () => usbApi.autoAttach(through, d.id, on), on ? `${d.name} attaches automatically` : `${d.name} no longer attaches automatically`);

  const installing = jobs.find((j) => j.title === "Install usbipd-win" && j.status === "running");
  const install = (method: "winget" | "msi") =>
    runTask(engine, "Install usbipd-win", (jobId, onOutput) => usbApi.install(method, jobId, onOutput).then((next) => client.setQueryData(USB_KEY, next)), {
      title: "Installed usbipd-win",
      invalidate: [],
      after: () => void client.invalidateQueries({ queryKey: USB_KEY }),
    });

  if (view.unsupported) {
    return (
      <EmptyState art={<Usb size={22} aria-hidden="true" />} title="Containers here can't have USB devices">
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
      {windows && tool && !tool.installed && <Setup tool={tool} installing={installing?.output.at(-1) ?? (installing ? "Starting…" : null)} onInstall={install} />}
      {windows && tool?.installed && tool.outdated && (
        <Banner
          tone="warn"
          icon={TriangleExclamationPoint}
          title={`usbipd-win ${tool.version ?? ""} is older than ${tool.minimum}`.replace("  ", " ")}
          actions={
            <Button isPending={!!installing} onPress={() => install(tool.install.winget ? "winget" : "msi")}>
              Update usbipd-win
            </Button>
          }
        >
          Version {tool.minimum} changed how devices attach to WSL, so Quayside drives {tool.minimum} and later. Updating keeps the devices you shared.
        </Banner>
      )}
      {view.error && (
        <Banner
          tone="danger"
          icon={TriangleExclamationPoint}
          title={windows ? "usbipd-win didn't list devices" : "Couldn't read this computer's USB devices"}
          actions={<Button onPress={() => void client.invalidateQueries({ queryKey: USB_KEY })}>Try Again</Button>}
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
            <EmptyState art={<Usb size={22} aria-hidden="true" />} title="No USB devices are plugged in">
              Plug one in and it shows here within a few seconds.
            </EmptyState>
          ) : (
            <ul className="device-rows" aria-label="USB devices">
              {plugged.map(row)}
            </ul>
          )}
          {unplugged.length > 0 && (
            <Section id="devices-unplugged" title="Shared, not plugged in" count={String(unplugged.length)} defaultCollapsed={false}>
              <ul className="device-rows" aria-label="Shared devices that aren't plugged in">
                {unplugged.map(row)}
              </ul>
            </Section>
          )}
          <p className="subtle devices-foot" role="note">
            <Info size={14} aria-hidden="true" />
            {windows
              ? `Quayside reads usbipd-win every ${USB_REFRESH / 1000} seconds while this page shows, and not at all otherwise. The last read took ${view.readMs} ms.`
              : `Quayside reads /sys every ${USB_REFRESH / 1000} seconds while this page shows, and not at all otherwise. The last read took ${view.readMs} ms.`}
          </p>
        </>
      )}
      {sharing && (
        <ShareDialog
          device={sharing}
          onClose={() => setSharing(null)}
          onShare={(force) => void act(sharing, "Couldn't share", () => usbApi.share(sharing.busId!, force), `Shared ${sharing.name}`)}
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
  const name = engineNames[engine];
  if (support) {
    return (
      <Banner tone="warn" icon={Ban} title={support} actions={<Button onPress={onSwitch}>Choose Another Engine</Button>}>
        {windows ? "You can still share and attach devices; WSL distros can use them, and Docker Engine or Podman can give them to containers." : null}
      </Banner>
    );
  }
  const place = devices?.place;
  const text = resting
    ? `${name} is resting. Attaching a device wakes it.`
    : windows
      ? `Containers on ${name} get the devices you attach to WSL${place ? `, through ${place}` : ""}.`
      : `Containers on ${name} can have these devices as they are.`;
  return (
    <div className="devices-engine" role="note">
      <Lamp spec={resting ? { tone: "idle", label: "Resting", icon: Circle } : { tone: "ok", label: name, icon: Circle, filled: true }} hideLabel={!resting} />
      <span className="devices-engine-text">
        {text}
        {looking && <span className="subtle"> Looking for their paths…</span>}
        {devices?.reason && <span className="devices-engine-note">{devices.reason}</span>}
        {windows && attached && saverOn && !resting && <span className="devices-engine-note">Resource saver keeps {name} awake while a device is attached, since resting would detach it.</span>}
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
  const Icon = KIND_ICONS[d.kind] ?? Usb;
  const ids = idsOf(d);
  const lamp = deviceLamp(d, users);
  const shared = d.state === "shared" || d.state === "attached" || d.state === "unplugged";
  const canAuto = windows && shared && (d.busId != null || d.auto != null);
  const menu = windows && shared && (d.busId != null || d.guid != null) ? [{ id: "unshare", label: "Stop Sharing…", icon: Ban, danger: true }] : [];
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
          {d.busId && <span>{windows ? `Bus ${d.busId}` : `Port ${d.busId}`}</span>}
          {d.serial && (
            <span>
              Serial <span className="mono">{d.serial}</span>
            </span>
          )}
        </span>
        {nodes.length > 0 && (
          <ul className="device-paths" aria-label={`Paths for ${d.name}`}>
            {nodes.map((n) => (
              <li key={n.path} className="device-path">
                <span className="device-path-kind">{n.kind === "serial" ? "Serial port" : "Device"}</span>
                <code className="mono" title={n.byId ?? undefined}>
                  {n.path}
                </code>
                <CopyButton value={deviceFlag(n.path)} label={`Copy --device ${n.path}`} />
              </li>
            ))}
          </ul>
        )}
        {d.state === "attached" && nodes.length === 0 && <span className="device-note">Its path in WSL shows once Quayside has looked where {engineName} runs.</span>}
        {d.forced && <span className="device-note">Shared with Force: Windows can't use it until you stop sharing it and restart Windows.</span>}
        {d.state === "incompatible" && <span className="device-note">usbipd-win can't share devices on this hub. Plug it into a port on the computer itself.</span>}
        {d.auto && <span className="device-note">{autoText(d, engineName)}</span>}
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
            <span aria-hidden="true">Attach automatically</span>
            <SwitchControl label={`Attach automatically: ${d.name}`} isSelected={d.auto != null} isDisabled={busy} onChange={onAuto} />
          </span>
        )}
        {windows && d.state === "notShared" && (
          <Button size="sm" icon={ShieldCheck} isPending={busy} onPress={onShare}>
            Share…
          </Button>
        )}
        {windows && d.state === "shared" && (
          <Button size="sm" icon={Usb} isPending={busy} onPress={onAttach}>
            Attach
          </Button>
        )}
        {windows && d.state === "attached" && (
          <Button size="sm" icon={Unplug} isPending={busy} onPress={onDetach}>
            Detach
          </Button>
        )}
        {menu.length > 0 && (
          <ActionMenu
            label={`More for ${d.name}`}
            actions={menu}
            onAction={(id) => id === "unshare" && onUnshare()}
            trigger={
              <AriaButton className="btn btn-icon btn-quiet btn-sm" aria-label={`More actions for ${d.name}`} isDisabled={busy}>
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
  const [force, setForce] = useState(false);
  const loses = takesFromWindows(device);
  return (
    <ModalOverlay className="modal-overlay" isOpen onOpenChange={(open) => !open && onClose()} isDismissable>
      <Modal className="modal">
        <Dialog className="dialog">
          {({ close }) => (
            <>
              <Heading slot="title" className="dialog-title">
                Share {device.name}?
              </Heading>
              <div className="dialog-body device-share">
                <ul className="labs-effects" aria-label="What sharing changes">
                  <li>
                    <ShieldCheck size={16} aria-hidden="true" />
                    Windows asks for administrator rights, once for this device.
                  </li>
                  <li>
                    <Usb size={16} aria-hidden="true" />
                    It stays with Windows until you attach it to WSL.
                  </li>
                  <li>
                    <Network size={16} aria-hidden="true" />
                    Other computers on your local network can attach it too, through the firewall rule usbipd-win adds.
                  </li>
                </ul>
                {loses && (
                  <Banner tone="warn" icon={TriangleExclamationPoint} title="Windows loses it while it's attached" quiet>
                    {loses}
                  </Banner>
                )}
                <Checkbox className="checkbox" isSelected={force} onChange={setForce}>
                  {({ isSelected }) => (
                    <>
                      <span className="checkbox-box" aria-hidden="true">
                        {isSelected && <Check size={12} strokeWidth={3} />}
                      </span>
                      Share with Force
                    </>
                  )}
                </Checkbox>
                <p className="field-description">For a device Windows won't let go of. Windows can't use it at all until you stop sharing it and restart Windows.</p>
                <Snippet text={`usbipd bind --busid ${device.busId}${force ? " --force" : ""}`} label="The command Quayside runs" lang="powershell" />
              </div>
              <div className="dialog-actions">
                <Button autoFocus onPress={close}>
                  Cancel
                </Button>
                <Button
                  variant="primary"
                  icon={ShieldCheck}
                  onPress={() => {
                    onShare(force);
                    close();
                  }}
                >
                  Share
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
  const plan = tool.install;
  const size = formatBytes(plan.bytes);
  return (
    <section className="devices-setup" aria-labelledby="devices-setup-title">
      <h2 id="devices-setup-title" className="devices-setup-title">
        Share USB devices with WSL
      </h2>
      <p className="devices-setup-lead">
        usbipd-win hands a USB device from Windows to WSL, where Docker Engine and Podman give it to containers. Microsoft's guide to{" "}
        <Link className="link" onPress={() => void openUrl("https://learn.microsoft.com/windows/wsl/connect-usb")}>
          connecting USB devices to WSL
        </Link>{" "}
        uses it too.
      </p>
      <ol className="gpu-checklist devices-steps" aria-label="Steps">
        <li className="gpu-checklist-item">
          <Lamp spec={installing ? { tone: "info", label: "Installing", icon: LoaderCircle, spin: true } : { tone: "idle", label: "To do", icon: CircleDashed }} hideLabel />
          <span className="gpu-checklist-text">
            <span className="gpu-checklist-title">Install usbipd-win</span>
            <span className="subtle">{installing ?? "Once, here. Windows asks for administrator rights."}</span>
          </span>
        </li>
        <li className="gpu-checklist-item">
          <Lamp spec={{ tone: "idle", label: "To do", icon: CircleDashed }} hideLabel />
          <span className="gpu-checklist-text">
            <span className="gpu-checklist-title">Share a device</span>
            <span className="subtle">Once for each device, with administrator rights. Sharing lasts until you stop it.</span>
          </span>
        </li>
        <li className="gpu-checklist-item">
          <Lamp spec={{ tone: "idle", label: "To do", icon: CircleDashed }} hideLabel />
          <span className="gpu-checklist-text">
            <span className="gpu-checklist-title">Attach it to WSL</span>
            <span className="subtle">No administrator rights. Containers then find it at a path like /dev/ttyUSB0.</span>
          </span>
        </li>
      </ol>
      <div className="devices-change">
        <p className="devices-change-title">What installing changes</p>
        <ul className="labs-effects">
          <li>
            <Download size={16} aria-hidden="true" />
            {plan.winget ? "winget downloads usbipd-win from its community repository and checks its hash" : `Downloads usbipd-win ${plan.version} from GitHub (${size}) and checks it against its SHA-256`}
          </li>
          <li>
            <ShieldCheck size={16} aria-hidden="true" />
            Windows asks for administrator rights to install it
          </li>
          <li>
            <Server size={16} aria-hidden="true" />
            Adds the usbipd service, which starts with Windows and shares only the devices you choose
          </li>
          <li>
            <Network size={16} aria-hidden="true" />
            Adds a Windows Firewall rule that lets your local network reach it on TCP port 3240
          </li>
        </ul>
        <Snippet text={plan.commands.join("\n")} label="The command Quayside runs" lang="powershell" />
      </div>
      <div className="devices-setup-actions">
        {plan.winget && (
          <Button variant="quiet" isDisabled={!!installing} onPress={() => onInstall("msi")}>
            Use the Installer ({size})
          </Button>
        )}
        <Button variant="primary" icon={Download} isPending={!!installing} onPress={() => onInstall(plan.winget ? "winget" : "msi")}>
          {plan.winget ? "Install with winget" : `Download and Install (${size})`}
        </Button>
      </div>
    </section>
  );
}
