import { openUrl } from "@tauri-apps/plugin-opener";
import { useQueryClient } from "@tanstack/react-query";
import { EngineGlyph } from "./art";
import { updateStep, useEngineUpdateNotices, useEngineVersions, versionsOf } from "./EngineUpdates";
import { Check, ChevronDown, Gauge, LoaderCircle, RefreshCw } from "lucide-react";
import { useState } from "react";
import { Button as AriaButton, Dialog, DialogTrigger, Heading, Popover } from "react-aria-components";
import { useNavigate } from "react-router";
import { api, type Blocker, type EngineErrorPayload, type EngineInfo } from "../lib/api";
import { useActivity } from "../lib/activity";
import { enginesElsewhere, useEngine } from "../lib/engine";
import { t, useT } from "../lib/i18n";
import { REMOTE_KEY, remoteApi } from "../lib/remoteEngines";
import { useUi } from "../lib/ui";
import { platform } from "../lib/platform";
import { AddRemoteButton, RemoteChip, RemoteEngineCards } from "./RemoteEngines";
import { elsewhereLamp, engineLamp, Lamp } from "./status";
import { useAskBeforeSwitch } from "../lib/portability";
import { Button } from "./ui";

const updateUrls: Record<EngineInfo["kind"], string> = {
  wslc: "https://learn.microsoft.com/windows/wsl/install",
  docker: "https://docs.docker.com/engine/install/",
  podman: `https://podman.io/docs/installation#${platform === "linux" ? "installing-on-linux" : platform}`,
  apple: "https://github.com/apple/container/releases",
  windows: "https://docs.docker.com/engine/install/binaries/#install-server-and-client-binaries-on-windows",
};

export function engineSentence(info: EngineInfo): string {
  const s = info.state;
  switch (s.kind) {
    case "ready":
      return `Version ${s.version}.`;
    case "stopped":
      if (info.kind === "apple") return `Version ${s.version}. Apple's container services are stopped.`;
      if (info.kind === "windows") return t("engines.windows.stopped", "Version {{version}}. Its service is stopped until Quayside needs it.", { version: s.version });
      return info.kind === "docker"
        ? `Version ${s.version}. Its WSL distro, ${s.machine}, is stopped.`
        : `Version ${s.version}. The ${s.machine} machine is stopped.`;
    case "setupRequired":
      return info.kind === "windows" ? s.reason : `Version ${s.version}. ${s.reason}`;
    case "outdated":
      return `Version ${s.version} is installed. Quayside needs ${s.minimum} or later.`;
    case "missing":
      if (platform !== "windows") return info.kind === "docker" ? "Not found. Install it, or put the docker CLI on your PATH, then check again." : "Not installed on this computer.";
      return info.kind === "docker"
        ? "Not found. If Docker Engine is installed in a WSL distro, start that distro, then check again."
        : "Not installed on this PC.";
    case "unreachable":
      return s.reason;
  }
}

export interface EngineNextStep {
  /** The button's words: "Use Podman", "Get Docker Engine", "Start", "Update"… */
  label: string;
  primary: boolean;
  pending: boolean;
  run: () => void;
}

/** One action per engine state, so the next step is never ambiguous. Null for the engine in use. */
export function useEngineAction(info: EngineInfo, isCurrent: boolean, onDone?: () => void): EngineNextStep | null {
  const { select, refresh, replaceInfo } = useEngine();
  const navigate = useNavigate();
  const { prepare, notify, installEngine, runTask, jobs } = useActivity();
  const { confirm } = useUi();
  const askBeforeSwitch = useAskBeforeSwitch();
  const versions = useEngineVersions();
  const t = useT();
  const [running, setPending] = useState(false);
  // An engine job outlives this hook (the popover unmounts when it closes), so a start, set-up
  // or install still running keeps the button pending when it opens again.
  const pending = running || jobs.some((j) => j.kind === "prepare" && j.engine === info.kind && j.status === "running");
  const step = updateStep(versionsOf(versions.data, info.kind), info);

  const run = (work: () => Promise<unknown>) => async () => {
    if (pending) return;
    setPending(true);
    try {
      await work();
      onDone?.();
    } catch (e) {
      const error = e as EngineErrorPayload;
      if (error.code !== "cancelled") notify({ tone: "danger", title: `Couldn't check ${info.displayName}`, description: error.detail ?? error.message }, "failure");
    } finally {
      setPending(false);
    }
  };

  /** The fix for what stops the engine: rename this PC, restart Windows, or repair a plug-in. */
  const blockerStep = (blocker: Blocker, pending: boolean, run: (work: () => Promise<unknown>) => () => void): EngineNextStep => {
    const failed = (title: string) => (e: EngineErrorPayload) => {
      if (e.code !== "cancelled") notify({ tone: "danger", title, description: e.detail ?? e.message }, "failure");
    };
    if (blocker.kind === "hostName" && blocker.pending) {
      return {
        label: "Restart Windows",
        primary: true,
        pending,
        run: run(async () => {
          onDone?.();
          const ok = await confirm({
            title: "Restart Windows now?",
            body: `This PC becomes ${blocker.pending} when Windows starts again. Save your work in other apps first.`,
            confirmLabel: "Restart",
          });
          if (ok) await api.hostRestart().catch(failed("Couldn't restart Windows"));
        }),
      };
    }
    if (blocker.kind === "hostName" && blocker.suggested) {
      const name = blocker.suggested;
      return {
        label: "Rename This PC…",
        primary: true,
        pending,
        run: run(async () => {
          onDone?.();
          const ok = await confirm({
            title: `Rename this PC to ${name}?`,
            body: `Windows asks for permission, and the new name applies after Windows restarts. Network shares and tools that use the old name, ${blocker.hostname}, need the new one.`,
            confirmLabel: "Rename",
          });
          if (!ok) return;
          await api.hostRename(name).catch(failed("Couldn't rename this PC"));
          await refresh();
        }),
      };
    }
    if (blocker.kind === "plugin" && blocker.product) {
      const { code, name } = blocker.product;
      return {
        label: "Repair Plug-in",
        primary: true,
        pending,
        run: run(async () => {
          runTask(info.kind, `Repair ${name}`, (jobId, onOutput) => api.wslPluginRepair(code, jobId, onOutput).finally(() => void refresh()), {
            title: `${name} repaired. Check WSL Containers again.`,
            invalidate: [],
          });
        }),
      };
    }
    return { label: "Check Again", primary: false, pending, run: run(refresh) };
  };

  if (isCurrent) return null;
  const s = info.state;
  switch (s.kind) {
    case "ready":
      return {
        label: `Use ${info.displayName}`,
        primary: true,
        pending,
        run: run(async () => {
          // An app with something this engine refuses gets a say first, over a closed popover;
          // otherwise this switches at once, as it always has.
          if (!(await askBeforeSwitch(info.kind, onDone))) return;
          await select(info.kind).catch((e: { message: string; detail?: string | null }) =>
            notify({ tone: "danger", title: `Couldn't switch to ${info.displayName}`, description: e.detail ?? e.message }, "failure"),
          );
        }),
      };
    case "stopped":
    case "setupRequired": {
      // Setting up Windows containers asks Windows for administrator approval, so it has a page
      // that shows what changes first.
      if (s.kind === "setupRequired" && info.kind === "windows") {
        return {
          label: t("engines.windows.setUp", "Set Up…"),
          primary: false,
          pending: false,
          run: () => {
            onDone?.();
            navigate("/windows-containers");
          },
        };
      }
      const title = s.kind === "stopped" ? `Start ${info.displayName}` : `Set Up ${info.displayName}`;
      return {
        label: s.kind === "stopped" ? "Start" : "Set Up",
        primary: false,
        pending,
        run: run(async () => {
          const next = await prepare(info.kind, title);
          if (next) replaceInfo(next);
          await refresh();
        }),
      };
    }
    case "missing":
    case "outdated": {
      // Quayside installs or updates the engine itself where it can; otherwise the engine's own page.
      if (step) {
        const title = step.action === "install" ? `Install ${info.displayName}` : `Update ${info.displayName}`;
        return {
          label: s.kind === "missing" ? `Get ${info.displayName}` : "Update",
          primary: false,
          pending,
          run: run(async () => {
            const next = await installEngine(info.kind, step.action, step.version, title);
            if (next) replaceInfo(next);
            await refresh();
          }),
        };
      }
      const url = s.kind === "missing" ? s.installUrl : updateUrls[info.kind];
      return { label: s.kind === "missing" ? `Get ${info.displayName}` : "Update", primary: false, pending: false, run: () => void openUrl(url) };
    }
    case "unreachable":
      if (info.blocker) return blockerStep(info.blocker, pending, run);
      return { label: "Check Again", primary: false, pending, run: run(refresh) };
  }
}

/** The engine's next step as a button, for Settings and the welcome page. */
export function EngineAction({ info, isCurrent, onDone }: { info: EngineInfo; isCurrent: boolean; onDone?: () => void }) {
  const step = useEngineAction(info, isCurrent, onDone);
  if (!step) return <span className="subtle">In use</span>;
  return (
    <Button size="sm" variant={step.primary ? "primary" : "default"} isPending={step.pending} onPress={step.run}>
      {step.label}
    </Button>
  );
}

/** An engine's logo. A status badge appears only when something needs attention. */
export function EngineMark({ kind, tone, size }: { kind: EngineInfo["kind"]; tone: string; size: number }) {
  return (
    <span className="engine-mark" aria-hidden="true">
      <EngineGlyph kind={kind} size={size} />
      {tone !== "ok" && <span className="engine-plate-badge" data-tone={tone} />}
    </span>
  );
}

export function EngineSwitcher() {
  const { engines, active, activeInfo, connected, refresh, remote, remotes } = useEngine();
  const { notify } = useActivity();
  const client = useQueryClient();
  const navigate = useNavigate();
  const t = useT();
  useEngineUpdateNotices(engines);
  const lamp = engineLamp(activeInfo?.state, connected);
  const [checking, setChecking] = useState(false);
  const [open, setOpen] = useState(false);
  const name = activeInfo?.displayName ?? "No engine";
  const t = useT();
  // The plate's Remote chip is part of its name, as it reads on screen.
  const where = remote ? ` ${t("engines.plate.remote", "Remote")}, ${activeInfo?.kind === "podman" ? "Podman" : "Docker Engine"} on ${remote.host}` : "";

  return (
    <DialogTrigger isOpen={open} onOpenChange={setOpen}>
      <AriaButton
        className="engine-plate"
        data-label={`${name}${remote ? " (remote)" : ""} · ${lamp.label}`}
        aria-label={`Engine ${activeInfo?.displayName ?? "None selected"}${where} (${lamp.label}). Change engine`}
      >
        {activeInfo ? (
          <EngineMark kind={activeInfo.kind} tone={lamp.tone} size={18} />
        ) : (
          <span className="engine-plate-lamp">
            <Lamp spec={lamp} hideLabel size={12} />
          </span>
        )}
        <span className="engine-plate-text">
          <span className="engine-plate-label">Engine</span>{" "}
          <span className="engine-plate-name">
            <span className="truncate">{activeInfo?.displayName ?? "None selected"}</span>
            {remote && <>{" "}<RemoteChip /></>}
          </span>
        </span>
        <ChevronDown size={14} className="subtle" aria-hidden="true" />
      </AriaButton>
      <Popover className="popover engine-popover" placement="bottom start" offset={6}>
        <Dialog className="engine-list" aria-label="Container engines">
          <div className="engine-list-head">
            <Heading slot="title" className="engine-list-title">
              Container engines
            </Heading>
            <Button
              size="sm"
              variant="quiet"
              icon={Gauge}
              onPress={() => {
                setOpen(false);
                navigate("/engines");
              }}
            >
              {t("engines.switcher.all", "All Engines")}
            </Button>
          </div>
          <ul className="engine-cards-list">
            {engines.map((info) => (
              <EngineCard key={info.kind} info={info} isCurrent={!remote && active?.kind === info.kind} connected={connected} onDone={() => setOpen(false)} />
            ))}
            {enginesElsewhere(engines).map((e) => (
              <li key={e.kind} className="engine-card2" data-elsewhere="" aria-disabled="true">
                <EngineGlyph kind={e.kind} size={40} />
                <span className="engine-card2-text">
                  <span className="engine-card2-name">{e.displayName}</span>
                  <span className="engine-card2-state">
                    <Lamp spec={elsewhereLamp} size={10} />
                  </span>
                  <span className="engine-card2-detail" title={e.reason}>{e.reason}</span>
                </span>
              </li>
            ))}
          </ul>
          <RemoteEngineCards onDone={() => setOpen(false)} />
          <div className="engine-list-foot">
            <span className="subtle">Each engine keeps its own containers and images.</span>
            <span className="engine-list-foot-actions">
              <AddRemoteButton onPress={() => setOpen(false)} />
              <Button
                size="sm"
                variant="quiet"
                icon={RefreshCw}
                isPending={checking}
                onPress={async () => {
                  setChecking(true);
                  try {
                    await Promise.all([refresh(), remotes.length ? remoteApi.check(true).then((o) => client.setQueryData(REMOTE_KEY, o)) : null]);
                  } catch (e) {
                    notify({ tone: "danger", title: "Couldn't check the engines", description: (e as EngineErrorPayload).message }, "failure");
                  } finally {
                    setChecking(false);
                  }
                }}
              >
                Check Again
              </Button>
            </span>
          </div>
        </Dialog>
      </Popover>
    </DialogTrigger>
  );
}

/**
 * One engine as a large card. The whole card is the button for its next step; engines that aren't
 * ready stay muted until you point at them.
 */
function EngineCard({ info, isCurrent, connected, onDone }: { info: EngineInfo; isCurrent: boolean; connected: boolean; onDone: () => void }) {
  const lamp = engineLamp(info.state, isCurrent ? connected : true);
  const step = useEngineAction(info, isCurrent, onDone);
  const ready = info.state.kind === "ready";
  const body = (
    <>
      <EngineGlyph kind={info.kind} size={40} />
      <span className="engine-card2-text">
        <span className="engine-card2-name">{info.displayName}</span>
        <span className="engine-card2-state">
          <Lamp spec={lamp} size={10} />
        </span>
        <span className="engine-card2-detail" title={engineSentence(info)}>{engineSentence(info)}</span>
      </span>
    </>
  );

  if (!step) {
    return (
      <li className="engine-card2" data-current="" data-ready="">
        {body}
        <span className="engine-card2-action engine-card2-inuse">
          <Check size={14} aria-hidden="true" /> In use
        </span>
      </li>
    );
  }
  return (
    <li>
      <AriaButton className="engine-card2" data-ready={ready || undefined} isPending={step.pending} onPress={step.run}>
        {body}
        <span className="engine-card2-action btn btn-sm" data-primary={step.primary || undefined}>
          {step.pending ? <LoaderCircle size={14} className="pull-spinner" aria-hidden="true" /> : null}
          {step.label}
        </span>
      </AriaButton>
    </li>
  );
}