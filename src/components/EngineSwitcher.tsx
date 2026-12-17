import { openUrl } from "@tauri-apps/plugin-opener";
import { EngineGlyph } from "./art";
import { ChevronDown, RefreshCw } from "lucide-react";
import { useState } from "react";
import { Button as AriaButton, Dialog, DialogTrigger, Heading, Popover } from "react-aria-components";
import type { EngineInfo } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useEngine } from "../lib/engine";
import { engineLamp, Lamp } from "./status";
import { Button } from "./ui";

const updateUrls: Record<EngineInfo["kind"], string> = {
  wslc: "https://learn.microsoft.com/windows/wsl/install",
  docker: "https://docs.docker.com/engine/install/",
  podman: "https://podman.io/docs/installation#windows",
};

export function engineSentence(info: EngineInfo): string {
  const s = info.state;
  switch (s.kind) {
    case "ready":
      return `Version ${s.version}.`;
    case "stopped":
      return `Version ${s.version}. The ${s.machine} machine is stopped.`;
    case "setupRequired":
      return `Version ${s.version}. ${s.reason}`;
    case "outdated":
      return `Version ${s.version} is installed. Berth needs ${s.minimum} or later.`;
    case "missing":
      return info.kind === "docker"
        ? "Not found. If Docker Engine is installed in a WSL distro, start that distro, then check again."
        : "Not installed on this PC.";
    case "unreachable":
      return s.reason;
  }
}

/** One action per engine state, so the next step is never ambiguous. */
export function EngineAction({ info, isCurrent, onDone }: { info: EngineInfo; isCurrent: boolean; onDone?: () => void }) {
  const { select, refresh, replaceInfo } = useEngine();
  const { prepare, notify } = useActivity();
  const [pending, setPending] = useState(false);

  const run = async (work: () => Promise<unknown>) => {
    setPending(true);
    try {
      await work();
      onDone?.();
    } finally {
      setPending(false);
    }
  };

  if (isCurrent) return <span className="subtle">In use</span>;
  const s = info.state;
  switch (s.kind) {
    case "ready":
      return (
        <Button
          size="sm"
          variant="primary"
          isPending={pending}
          onPress={() =>
            run(() =>
              select(info.kind).catch((e: { message: string }) =>
                notify({ tone: "danger", title: `Couldn't switch to ${info.displayName}`, description: e.message }, "failure"),
              ),
            )
          }
        >
          Use {info.displayName}
        </Button>
      );
    case "stopped":
    case "setupRequired": {
      const title = s.kind === "stopped" ? `Start ${info.displayName}` : `Set Up ${info.displayName}`;
      return (
        <Button
          size="sm"
          isPending={pending}
          onPress={() =>
            run(async () => {
              const next = await prepare(info.kind, title);
              if (next) replaceInfo(next);
              await refresh();
            })
          }
        >
          {s.kind === "stopped" ? "Start" : "Set Up"}
        </Button>
      );
    }
    case "missing":
      return (
        <Button size="sm" onPress={() => void openUrl(s.installUrl)}>
          Get {info.displayName}
        </Button>
      );
    case "outdated":
      return (
        <Button size="sm" onPress={() => void openUrl(updateUrls[info.kind])}>
          Update
        </Button>
      );
    case "unreachable":
      return (
        <Button size="sm" isPending={pending} onPress={() => run(refresh)}>
          Check Again
        </Button>
      );
  }
}

/** An engine's logo with a small status badge in its corner. */
export function EngineMark({ kind, tone, size }: { kind: EngineInfo["kind"]; tone: string; size: number }) {
  return (
    <span className="engine-mark" aria-hidden="true">
      <EngineGlyph kind={kind} size={size} />
      <span className="engine-plate-badge" data-tone={tone} />
    </span>
  );
}

export function EngineSwitcher() {
  const { engines, active, activeInfo, connected, refresh } = useEngine();
  const lamp = engineLamp(activeInfo?.state, connected);
  const [checking, setChecking] = useState(false);
  const [open, setOpen] = useState(false);

  return (
    <DialogTrigger isOpen={open} onOpenChange={setOpen}>
      <AriaButton
        className="engine-plate"
        data-label={`${activeInfo?.displayName ?? "No engine"} · ${lamp.label}`}
        aria-label={`Engine: ${activeInfo?.displayName ?? "none"}, ${lamp.label}. Change engine`}
      >
        {activeInfo ? (
          <EngineMark kind={activeInfo.kind} tone={lamp.tone} size={22} />
        ) : (
          <span className="engine-plate-lamp">
            <Lamp spec={lamp} hideLabel size={12} />
          </span>
        )}
        <span className="engine-plate-text">
          <span className="engine-plate-label">Engine</span>
          <span className="engine-plate-name truncate">{activeInfo?.displayName ?? "None selected"}</span>
        </span>
        <ChevronDown size={14} className="subtle" aria-hidden="true" />
      </AriaButton>
      <Popover className="popover" placement="bottom start" offset={6}>
        <Dialog className="engine-list" aria-label="Container engines">
          <Heading slot="title" className="visually-hidden">
            Container engines
          </Heading>
          {engines.map((info) => (
            <EngineRow key={info.kind} info={info} isCurrent={active?.kind === info.kind} connected={connected} onDone={() => setOpen(false)} />
          ))}
          <div className="engine-list-foot">
            <span className="subtle">Each engine keeps its own containers and images.</span>
            <Button
              size="sm"
              variant="quiet"
              icon={RefreshCw}
              isPending={checking}
              onPress={async () => {
                setChecking(true);
                try {
                  await refresh();
                } finally {
                  setChecking(false);
                }
              }}
            >
              Check Again
            </Button>
          </div>
        </Dialog>
      </Popover>
    </DialogTrigger>
  );
}

function EngineRow({ info, isCurrent, connected, onDone }: { info: EngineInfo; isCurrent: boolean; connected: boolean; onDone: () => void }) {
  return (
    <div className="engine-option" data-current={isCurrent || undefined}>
      <EngineMark kind={info.kind} tone={engineLamp(info.state, isCurrent ? connected : true).tone} size={20} />
      <span className="engine-option-name">
        {info.displayName} <span className="subtle" style={{ fontWeight: 400 }}>· {engineLamp(info.state, isCurrent ? connected : true).label}</span>
      </span>
      <span className="engine-option-detail">{engineSentence(info)}</span>
      <span className="engine-option-action">
        <EngineAction info={info} isCurrent={isCurrent} onDone={onDone} />
      </span>
    </div>
  );
}
