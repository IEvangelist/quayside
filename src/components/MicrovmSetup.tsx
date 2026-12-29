import { useQueryClient } from "@tanstack/react-query";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { ChevronRight, CircleCheck, CircleDashed, CircleX, Cpu, Download, FolderOpen, HardDrive, MoreHorizontal, Power, RefreshCw, RotateCcw, Trash2, TriangleExclamationPoint, X } from "lucide-react";
import { useId, useState } from "react";
import { Button as AriaButton } from "react-aria-components";
import { useActivity } from "../lib/activity";
import { api, type EngineErrorPayload } from "../lib/api";
import { formatBytes } from "../lib/format";
import { hypervisorText, megabytesText, MICROVM_SETUP_KEY, microvmApi, useMicrovmActions, WHP, type MicrovmSetup } from "../lib/microvm";
import { useUi } from "../lib/ui";
import { Section } from "./Section";
import { Lamp, type LampSpec } from "./status";
import { ActionMenu, Banner, Button, IconButton } from "./ui";

/**
 * What microVM sandboxes need on this PC, as a setup checklist: Windows Hypervisor Platform (turned
 * on through Windows' permission prompt, after saying it takes a restart) and the pinned NVX runtime
 * (downloaded in Activity and checked against its SHA-256s). Shown while the Labs flag is on.
 */
export function MicrovmSection({ setup }: { setup: MicrovmSetup }) {
  const client = useQueryClient();
  const { notify } = useActivity();
  const { confirm } = useUi();
  const { downloading, progress, failure, download, remove, enableHypervisor, cancelDownload } = useMicrovmActions();
  const [checking, setChecking] = useState(false);
  const [turning, setTurning] = useState(false);
  const [licenses, setLicenses] = useState(false);
  const licensesId = useId();
  const hv = hypervisorText(setup.hypervisor.state);
  const runtime = setup.runtime;
  const fraction = progress ? Math.min(1, progress.bytes / Math.max(1, progress.total)) : null;

  const recheck = async () => {
    setChecking(true);
    try {
      client.setQueryData(MICROVM_SETUP_KEY, await microvmApi.setup());
    } catch (e) {
      notify({ tone: "danger", title: "Couldn't check microVM sandboxes", description: (e as EngineErrorPayload).message }, "failure");
    } finally {
      setChecking(false);
    }
  };
  const turnOn = async () => {
    setTurning(true);
    try {
      if (await enableHypervisor()) notify({ tone: "ok", title: `${WHP} is on`, description: "Restart Windows to finish turning it on." }, "success");
    } finally {
      setTurning(false);
    }
  };
  const restart = async () => {
    const ok = await confirm({
      title: "Restart Windows now?",
      body: `${WHP} finishes turning on as Windows starts again. Save your work in other apps first.`,
      confirmLabel: "Restart",
    });
    if (!ok) return;
    try {
      await api.hostRestart();
    } catch (e) {
      notify({ tone: "danger", title: "Couldn't restart Windows", description: (e as EngineErrorPayload).message }, "failure");
    }
  };

  const hvLamp: LampSpec = { tone: hv.tone, label: hv.label, icon: setup.hypervisor.state === "ready" ? CircleCheck : setup.hypervisor.state === "off" ? CircleDashed : TriangleExclamationPoint };
  const runtimeLamp: LampSpec = downloading
    ? { tone: "info", label: "Downloading", icon: Download }
    : runtime.installed
      ? { tone: "ok", label: "Downloaded", icon: CircleCheck }
      : failure
        ? { tone: "danger", label: "Didn't download", icon: CircleX }
        : { tone: "idle", label: "Not downloaded", icon: CircleDashed };
  const what = `OpenVMM with ${runtime.kernel}, an ${runtime.initramfs} initramfs and ${runtime.userland}.`;

  return (
    <Section title="microVMs" count={setup.running || undefined}>
      <ul className="storage-rows microvm-setup" aria-label="What microVM sandboxes need">
        <li className="storage-row">
          <span className="fact-icon" aria-hidden="true">
            <Cpu size={16} />
          </span>
          <span className="storage-row-text">
            <span className="storage-row-title">{WHP}</span>
            <span className="subtle">{setup.hypervisor.state === "restart" && setup.hypervisor.detail ? `${hv.hint} Windows said: ${setup.hypervisor.detail}` : hv.hint}</span>
          </span>
          <Lamp spec={hvLamp} />
          {setup.hypervisor.state === "off" && (
            <Button size="sm" variant="primary" icon={Power} isPending={turning} onPress={() => void turnOn()}>
              Turn On…
            </Button>
          )}
          {setup.hypervisor.state === "restart" && (
            <Button size="sm" icon={RotateCcw} onPress={() => void restart()}>
              Restart Windows…
            </Button>
          )}
          {setup.hypervisor.state !== "ready" && (
            <IconButton size="sm" icon={RefreshCw} label="Check again" tooltip="Check again" isPending={checking} onPress={() => void recheck()} />
          )}
        </li>
        <li className="storage-row">
          <span className="fact-icon" aria-hidden="true">
            <HardDrive size={16} />
          </span>
          <span className="storage-row-text">
            <span className="storage-row-title">
              NVX runtime <span className="mono subtle microvm-tag">{runtime.tag}</span>
            </span>
            <span className="subtle">
              {runtime.installed
                ? `${what} ${formatBytes(runtime.diskBytes)} in Quayside's data folder.`
                : `${what} A ${megabytesText(runtime.downloadBytes)} download from GitHub; each file is checked against the SHA-256 Quayside pins.`}
            </span>
            {downloading && (
              <span className="progress microvm-progress">
                <span
                  className="progress-track"
                  role="progressbar"
                  aria-label="Downloading the microVM runtime"
                  aria-valuemin={0}
                  aria-valuemax={100}
                  aria-valuenow={fraction == null ? undefined : Math.round(fraction * 100)}
                >
                  <span className="progress-fill" style={fraction == null ? undefined : { transform: `scaleX(${fraction})` }} />
                </span>
                <span className="subtle num">{progress ? `${Math.round(progress.bytes / 1_000_000)} of ${Math.round(progress.total / 1_000_000)} MB` : "Starting the download…"}</span>
              </span>
            )}
          </span>
          <Lamp spec={runtimeLamp} />
          {downloading ? (
            <Button size="sm" variant="quiet" icon={X} onPress={() => void cancelDownload()}>
              Cancel
            </Button>
          ) : runtime.installed ? (
            <ActionMenu
              label="microVM runtime actions"
              actions={[
                ...(runtime.folder ? [{ id: "folder", label: "Show in Folder", icon: FolderOpen }] : []),
                { id: "remove", label: "Remove Runtime", icon: Trash2, danger: true, disabled: setup.running > 0, hint: setup.running > 0 ? "Stop every microVM sandbox first" : undefined },
              ]}
              onAction={(id) => {
                if (id === "folder" && runtime.folder) void revealItemInDir(runtime.folder);
                else if (id === "remove") void remove();
              }}
              trigger={<IconButton size="sm" icon={MoreHorizontal} label="More actions for the microVM runtime" />}
            />
          ) : (
            <Button size="sm" variant={setup.hypervisor.state === "ready" ? "primary" : undefined} icon={Download} onPress={() => void download()}>
              Download
            </Button>
          )}
        </li>
      </ul>
      {failure && (
        <Banner
          tone="danger"
          icon={TriangleExclamationPoint}
          title="The microVM runtime didn't download"
          actions={
            <Button size="sm" onPress={() => void download()}>
              Try Again
            </Button>
          }
        >
          {failure.message}
          {failure.detail && <pre className="mono microvm-detail">{failure.detail}</pre>}
        </Banner>
      )}
      <p className="setting-hint">
        {setup.ready
          ? "Ready. In New Sandbox, choose OpenVMM microVM as the kernel: a small VM of its own with Linux, Ubuntu and a disk, and no container engine."
          : "A microVM sandbox runs without a container engine, in a small VM of its own with Linux, Ubuntu and a disk. It needs both of these."}
        {setup.running > 0 ? ` ${setup.running === 1 ? "One is" : `${setup.running} are`} running now.` : ""}
      </p>
      <div className="run-more">
        <AriaButton className="netc-disclosure" aria-expanded={licenses} aria-controls={licenses ? licensesId : undefined} onPress={() => setLicenses((l) => !l)}>
          <ChevronRight size={14} aria-hidden="true" className="netc-chevron" />
          Licenses of what it runs
        </AriaButton>
        {licenses && (
          <ul id={licensesId} className="microvm-licenses" aria-label="Licenses of the microVM runtime">
            {runtime.licenses.map((l) => (
              <li key={l.component}>
                <span className="microvm-license-name">{l.component}</span>
                <span className="subtle">
                  {l.license}
                  {l.source ? `. Source: ${l.source}.` : "."}
                </span>
              </li>
            ))}
          </ul>
        )}
      </div>
    </Section>
  );
}
