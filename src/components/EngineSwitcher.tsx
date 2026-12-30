import { openUrl } from "@tauri-apps/plugin-opener";
import { useQueryClient } from "@tanstack/react-query";
import { EngineGlyph } from "./art";
import { updateStep, useEngineUpdateNotices, useEngineVersions, versionsOf } from "./EngineUpdates";
import { Check, ChevronDown, Gauge, LoaderCircle, RefreshCw } from "lucide-react";
import { useState } from "react";
import { Button as AriaButton, Dialog, DialogTrigger, Heading, Popover } from "react-aria-components";
import { useNavigate } from "react-router";
import { api, type Blocker, type EngineErrorPayload, type EngineInfo } from "../lib/api";
import { useActivity, useJobs } from "../lib/activity";
import { enginesElsewhere, useEngine } from "../lib/engine";
import { t, useT } from "../lib/i18n";
import { checkRemotes } from "../lib/remoteEngines";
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
      return t("engineSwitcher.sentence.ready", "Version {{version}}.", { version: s.version });
    case "stopped":
      if (info.kind === "apple") return t("engineSwitcher.sentence.appleStopped", "Version {{version}}. Apple's container services are stopped.", { version: s.version });
      if (info.kind === "windows") return t("engines.windows.stopped", "Version {{version}}. Its service is stopped until Quayside needs it.", { version: s.version });
      return info.kind === "docker"
        ? t("engineSwitcher.sentence.distroStopped", "Version {{version}}. Its WSL distro, {{distro}}, is stopped.", { version: s.version, distro: s.machine })
        : t("engineSwitcher.sentence.machineStopped", "Version {{version}}. The {{machine}} machine is stopped.", { version: s.version, machine: s.machine });
    case "setupRequired":
      return info.kind === "windows" ? s.reason : t("engineSwitcher.sentence.setupRequired", "Version {{version}}. {{reason}}", { version: s.version, reason: s.reason });
    case "outdated":
      return t("engineSwitcher.sentence.outdated", "Version {{version}} is installed. Quayside needs {{minimum}} or later.", { version: s.version, minimum: s.minimum });
    case "missing":
      if (platform !== "windows")
        return info.kind === "docker"
          ? t("engineSwitcher.sentence.dockerMissing", "Not found. Install it, or put the docker CLI on your PATH, then check again.")
          : t("engineSwitcher.sentence.missingComputer", "Not installed on this computer.");
      return info.kind === "docker"
        ? t("engineSwitcher.sentence.dockerMissingWsl", "Not found. If Docker Engine is installed in a WSL distro, start that distro, then check again.")
        : t("engineSwitcher.sentence.missingPc", "Not installed on this PC.");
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
  const { prepare, notify, installEngine, runTask } = useActivity();
  const { confirm } = useUi();
  const askBeforeSwitch = useAskBeforeSwitch();
  const versions = useEngineVersions();
  const t = useT();
  const [running, setPending] = useState(false);
  // An engine job outlives this hook (the popover unmounts when it closes), so a start, set-up
  // or install still running keeps the button pending when it opens again.
  const preparing = useJobs((jobs) => jobs.some((j) => j.kind === "prepare" && j.engine === info.kind && j.status === "running"));
  const pending = running || preparing;
  const step = updateStep(versionsOf(versions.data, info.kind), info);

  const run = (work: () => Promise<unknown>) => async () => {
    if (pending) return;
    setPending(true);
    try {
      await work();
      onDone?.();
    } catch (e) {
      const error = e as EngineErrorPayload;
      if (error.code !== "cancelled") notify({ tone: "danger", title: t("engineSwitcher.action.checkFailed", "Couldn't check {{engine}}", { engine: info.displayName }), description: error.detail ?? error.message }, "failure");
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
      const next = blocker.pending;
      return {
        label: t("engineSwitcher.blocker.restart", "Restart Windows"),
        primary: true,
        pending,
        run: run(async () => {
          onDone?.();
          const ok = await confirm({
            title: t("engineSwitcher.blocker.restartConfirm", "Restart Windows now?"),
            body: t("engineSwitcher.blocker.restartBody", "This PC becomes {{name}} when Windows starts again. Save your work in other apps first.", { name: next }),
            confirmLabel: t("engineSwitcher.blocker.restartAction", "Restart"),
          });
          if (ok) await api.hostRestart().catch(failed(t("engineSwitcher.blocker.restartFailed", "Couldn't restart Windows")));
        }),
      };
    }
    if (blocker.kind === "hostName" && blocker.suggested) {
      const name = blocker.suggested;
      return {
        label: t("engineSwitcher.blocker.rename", "Rename This PC…"),
        primary: true,
        pending,
        run: run(async () => {
          onDone?.();
          const ok = await confirm({
            title: t("engineSwitcher.blocker.renameConfirm", "Rename this PC to {{name}}?", { name }),
            body: t(
              "engineSwitcher.blocker.renameBody",
              "Windows asks for permission, and the new name applies after Windows restarts. Network shares and tools that use the old name, {{old}}, need the new one.",
              { old: blocker.hostname },
            ),
            confirmLabel: t("engineSwitcher.blocker.renameAction", "Rename"),
          });
          if (!ok) return;
          await api.hostRename(name).catch(failed(t("engineSwitcher.blocker.renameFailed", "Couldn't rename this PC")));
          await refresh();
        }),
      };
    }
    if (blocker.kind === "plugin" && blocker.product) {
      const { code, name } = blocker.product;
      return {
        label: t("engineSwitcher.blocker.repair", "Repair Plug-in"),
        primary: true,
        pending,
        run: run(async () => {
          runTask(info.kind, t("engineSwitcher.blocker.repairTask", "Repair {{name}}", { name }), (jobId, onOutput) => api.wslPluginRepair(code, jobId, onOutput).finally(() => void refresh()), {
            title: t("engineSwitcher.blocker.repaired", "{{name}} repaired. Check WSL Containers again.", { name }),
            invalidate: [],
          });
        }),
      };
    }
    return { label: t("engineSwitcher.checkAgain", "Check Again"), primary: false, pending, run: run(refresh) };
  };

  if (isCurrent) return null;
  const s = info.state;
  switch (s.kind) {
    case "ready":
      return {
        label: t("engineSwitcher.action.use", "Use {{engine}}", { engine: info.displayName }),
        primary: true,
        pending,
        run: run(async () => {
          // An app with something this engine refuses gets a say first, over a closed popover;
          // otherwise this switches at once, as it always has.
          if (!(await askBeforeSwitch(info.kind, onDone))) return;
          await select(info.kind).catch((e: { message: string; detail?: string | null }) =>
            notify({ tone: "danger", title: t("engineSwitcher.action.switchFailed", "Couldn't switch to {{engine}}", { engine: info.displayName }), description: e.detail ?? e.message }, "failure"),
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
      const title =
        s.kind === "stopped" ? t("engineSwitcher.action.startTask", "Start {{engine}}", { engine: info.displayName }) : t("engineSwitcher.action.setUpTask", "Set Up {{engine}}", { engine: info.displayName });
      return {
        label: s.kind === "stopped" ? t("engineSwitcher.action.start", "Start") : t("engineSwitcher.action.setUp", "Set Up"),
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
      const label = s.kind === "missing" ? t("engineSwitcher.action.get", "Get {{engine}}", { engine: info.displayName }) : t("engineSwitcher.action.update", "Update");
      if (step) {
        const title =
          step.action === "install"
            ? t("engineSwitcher.action.installTask", "Install {{engine}}", { engine: info.displayName })
            : t("engineSwitcher.action.updateTask", "Update {{engine}}", { engine: info.displayName });
        return {
          label,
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
      return { label, primary: false, pending: false, run: () => void openUrl(url) };
    }
    case "unreachable":
      if (info.blocker) return blockerStep(info.blocker, pending, run);
      return { label: t("engineSwitcher.checkAgain", "Check Again"), primary: false, pending, run: run(refresh) };
  }
}

/** The engine's next step as a button, for Settings and the welcome page. */
export function EngineAction({ info, isCurrent, onDone }: { info: EngineInfo; isCurrent: boolean; onDone?: () => void }) {
  const t = useT();
  const step = useEngineAction(info, isCurrent, onDone);
  if (!step) return <span className="subtle">{t("engineSwitcher.inUse", "In use")}</span>;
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
  const { engines, detecting, active, activeInfo, connected, refresh, remote, remotes } = useEngine();
  const { notify } = useActivity();
  const client = useQueryClient();
  const navigate = useNavigate();
  const t = useT();
  useEngineUpdateNotices(engines, active && !active.remote ? active.kind : null);
  const lamp = engineLamp(activeInfo?.state, connected);
  const [checking, setChecking] = useState(false);
  const [open, setOpen] = useState(false);
  const name = activeInfo?.displayName ?? t("engineSwitcher.plate.noEngine", "No engine");
  const shown = activeInfo?.displayName ?? t("engineSwitcher.plate.none", "None selected");
  // i18n-ignore: product names.
  const product = activeInfo?.kind === "podman" ? "Podman" : "Docker Engine";
  // The plate's visible words, and its Remote chip, are part of its name, as they read on screen.
  const engineWord = t("engineSwitcher.plate.engine", "Engine");
  const plateName = remote
    ? t("engineSwitcher.plate.labelRemote", "{{engine}} {{name}} {{remote}}, {{product}} on {{host}} ({{state}}). Change engine", {
        engine: engineWord,
        name: shown,
        remote: t("engines.plate.remote", "Remote"),
        product,
        host: remote.host,
        state: lamp.label,
      })
    : t("engineSwitcher.plate.label", "{{engine}} {{name}} ({{state}}). Change engine", { engine: engineWord, name: shown, state: lamp.label });
  // What the collapsed sidebar shows beside the plate.
  const plateHint = remote ? t("engineSwitcher.plate.hintRemote", "{{name}} (remote) · {{state}}", { name, state: lamp.label }) : `${name} · ${lamp.label}`;

  return (
    <DialogTrigger isOpen={open} onOpenChange={setOpen}>
      <AriaButton className="engine-plate" data-label={plateHint} aria-label={plateName}>
        {activeInfo ? (
          <EngineMark kind={activeInfo.kind} tone={lamp.tone} size={18} />
        ) : (
          <span className="engine-plate-lamp">
            <Lamp spec={lamp} hideLabel size={12} />
          </span>
        )}
        <span className="engine-plate-text">
          <span className="engine-plate-label">{engineWord}</span>{" "}
          <span className="engine-plate-name">
            <span className="truncate">{shown}</span>
            {remote && <>{" "}<RemoteChip /></>}
          </span>
        </span>
        <ChevronDown size={14} className="subtle" aria-hidden="true" />
      </AriaButton>
      <Popover className="popover engine-popover" placement="bottom start" offset={6}>
        <Dialog className="engine-list" aria-label={t("engineSwitcher.list.title", "Container engines")}>
          <div className="engine-list-head">
            <Heading slot="title" className="engine-list-title">
              {t("engineSwitcher.list.title", "Container engines")}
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
            {detecting && (
              <li className="engine-card2" data-looking="">
                <LoaderCircle size={20} className="pull-spinner" aria-hidden="true" />
                {t("engineSwitcher.list.looking", "Looking for other engines…")}
              </li>
            )}
            {enginesElsewhere(engines, detecting).map((e) => (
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
            <span className="subtle">{t("engineSwitcher.list.foot", "Each engine keeps its own containers and images.")}</span>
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
                    await Promise.all([refresh(), remotes.length ? checkRemotes(client, true) : null]);
                  } catch (e) {
                    notify({ tone: "danger", title: t("engineSwitcher.list.checkFailed", "Couldn't check the engines"), description: (e as EngineErrorPayload).message }, "failure");
                  } finally {
                    setChecking(false);
                  }
                }}
              >
                {t("engineSwitcher.checkAgain", "Check Again")}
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
  const t = useT();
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
          <Check size={14} aria-hidden="true" /> {t("engineSwitcher.inUse", "In use")}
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