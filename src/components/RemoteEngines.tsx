import { useQueryClient } from "@tanstack/react-query";
import { Check, CircleDashed, LoaderCircle, Plus } from "lucide-react";
import { lazy, Suspense, useEffect, useState } from "react";
import { Button as AriaButton } from "react-aria-components";
import { useActivity } from "../lib/activity";
import { useEngine } from "../lib/engine";
import { t as translate, useT, type Translate } from "../lib/i18n";
import { useAskBeforeSwitch } from "../lib/portability";
import {
  closeAddRemote,
  latencyLamp,
  latencySentence,
  openAddRemote,
  useLatency,
  remoteSentence,
  useAddRemoteDialog,
  type Latency,
  type RemoteView,
} from "../lib/remoteEngines";
import { EngineGlyph } from "./art";
import { engineLamp, Lamp, type LampSpec } from "./status";
import { Button } from "./ui";

const AddRemoteEngineDialog = lazy(() => import("./AddRemoteEngine"));

/** The REMOTE stencil chip, painted on whatever stands for an engine on another computer. */
export function RemoteChip() {
  const t = useT();
  return <span className="labs-chip stencil remote-chip">{t("engines.plate.remote", "Remote")}</span>;
}

/** The round trip to a remote engine's host as a lamp, with the full sentence on hover. A new reading renders this and nothing around it. */
export function LatencyLamp({ id, name, latency, size = 10 }: { id: string; name: string; latency: Latency | null | undefined; size?: number }) {
  useT();
  const now = useLatency(id, latency);
  return (
    <span className="remote-latency" title={latencySentence(name, now)}>
      <Lamp spec={latencyLamp(now)} size={size} />
    </span>
  );
}

/** The status bar's REMOTE chip: where the engine in use is, and how far away. */
export function RemoteStatus() {
  useT();
  const { remote, remotes } = useEngine();
  const view = remote ? remotes.find((r) => r.id === remote.id) : undefined;
  const latency = useLatency(remote?.id, view?.latency);
  if (!remote) return null;
  return (
    <span className="statusbar-item remote-status" title={latencySentence(remote.name, latency)}>
      <RemoteChip />
      <span className="truncate mono">{view?.label ?? remote.host}</span>
      <Lamp spec={latencyLamp(latency)} size={12} />
    </span>
  );
}

/** A remote engine's lamp: its state once read, "Checking" while it's first read, or "Not checked" before then. */
export function remoteStateLamp(view: RemoteView, isCurrent: boolean, connected: boolean, t: Translate = translate): LampSpec {
  if (view.checkedMs == null && !isCurrent && view.info.state.kind !== "ready") {
    return view.checking
      ? { tone: "idle", label: t("remoteEngineParts.checking", "Checking"), icon: LoaderCircle, spin: true }
      : { tone: "idle", label: t("remoteEngineParts.notChecked", "Not checked"), icon: CircleDashed };
  }
  return engineLamp(view.info.state, isCurrent ? connected : true);
}

/** Mounts Add Remote Engine once, for the switcher, Settings, the Welcome page and the palette. */
export function RemoteEngineDialogHost() {
  const { open, edit, test } = useAddRemoteDialog();
  if (!open) return null;
  return (
    <Suspense fallback={null}>
      <AddRemoteEngineDialog edit={edit} autoTest={!!test} onClose={closeAddRemote} />
    </Suspense>
  );
}

/** Reads each remote engine's state when something shows them, at most once a minute per engine. */
export function useRemoteCheck(enabled: boolean) {
  const client = useQueryClient();
  const [checking, setChecking] = useState(enabled);
  useEffect(() => {
    if (!enabled) return;
    let live = true;
    import("../lib/remoteCheck")
      .then(({ checkRemotes }) => checkRemotes(client, false))
      .catch(() => undefined)
      .finally(() => live && setChecking(false));
    return () => {
      live = false;
    };
  }, [client, enabled]);
  return checking;
}

/** Switches to a remote engine, saying why when it doesn't answer. An app with something the engine refuses gets a say first. */
export function useUseRemote(onDone?: () => void) {
  const t = useT();
  const { selectRemote } = useEngine();
  const { notify } = useActivity();
  const askBeforeSwitch = useAskBeforeSwitch();
  const [pending, setPending] = useState<string | null>(null);
  const use = async (view: RemoteView) => {
    if (pending) return;
    if (!(await askBeforeSwitch({ remote: view.id, name: view.name }, onDone))) return;
    setPending(view.id);
    try {
      await selectRemote(view.id);
      onDone?.();
    } catch (e) {
      const error = e as { message: string; detail?: string | null };
      notify({ tone: "danger", title: t("remoteEngineParts.switchFailed", "Couldn't switch to {{name}}", { name: view.name }), description: error.detail ?? error.message }, "failure");
    } finally {
      setPending(null);
    }
  };
  return { pending, use };
}

/** One remote engine in the switcher: the whole card is its next step, like a local engine's. */
function RemoteCard({ view, isCurrent, connected, pending, onUse }: { view: RemoteView; isCurrent: boolean; connected: boolean; pending: boolean; onUse: () => void }) {
  const t = useT();
  const lamp = remoteStateLamp(view, isCurrent, connected, t);
  const ready = view.info.state.kind === "ready";
  const sentence = remoteSentence(view);
  const body = (
    <>
      <EngineGlyph kind={view.kind} size={40} />
      <span className="engine-card2-text">
        <span className="engine-card2-name remote-card-name">
          <span className="truncate">{view.name}</span>
          <RemoteChip />
        </span>
        <span className="engine-card2-state">
          {isCurrent ? <LatencyLamp id={view.id} name={view.name} latency={view.latency} /> : <Lamp spec={lamp} size={10} />}
        </span>
        <span className="engine-card2-detail mono" title={sentence}>
          {sentence}
        </span>
      </span>
    </>
  );
  if (isCurrent) {
    return (
      <li className="engine-card2" data-current="" data-ready="" data-remote={view.id}>
        {body}
        <span className="engine-card2-action engine-card2-inuse">
          <Check size={14} aria-hidden="true" /> {t("remoteEngineParts.inUse", "In use")}
        </span>
      </li>
    );
  }
  return (
    <li>
      <AriaButton className="engine-card2" data-ready={ready || undefined} data-remote={view.id} isPending={pending} onPress={onUse}>
        {body}
        <span className="engine-card2-action btn btn-sm" data-primary={ready || undefined}>
          {pending ? <LoaderCircle size={14} className="pull-spinner" aria-hidden="true" /> : null}
          {t("remoteEngineParts.use", "Use")}
        </span>
      </AriaButton>
    </li>
  );
}

/** The switcher's remote engines, under the local ones, read when the list opens. */
export function RemoteEngineCards({ onDone }: { onDone: () => void }) {
  const t = useT();
  const { remotes, remote, connected } = useEngine();
  const { pending, use } = useUseRemote(onDone);
  useRemoteCheck(remotes.length > 0);
  if (!remotes.length) return null;
  return (
    <>
      <h3 className="engine-list-title remote-list-title" id="remote-engines-title">
        {t("remoteEngineParts.title", "Remote engines")}
      </h3>
      <ul className="engine-cards-list" aria-labelledby="remote-engines-title">
        {remotes.map((view) => (
          <RemoteCard key={view.id} view={view} isCurrent={remote?.id === view.id} connected={connected} pending={pending === view.id} onUse={() => void use(view)} />
        ))}
      </ul>
    </>
  );
}

/** The Add Remote Engine button, for the switcher's foot, Settings and the Welcome page. */
export function AddRemoteButton({ onPress, variant = "quiet", size = "sm" }: { onPress?: () => void; variant?: "quiet" | "default"; size?: "sm" | "md" }) {
  const t = useT();
  return (
    <Button
      size={size}
      variant={variant}
      icon={Plus}
      onPress={() => {
        onPress?.();
        openAddRemote();
      }}
    >
      {t("remoteEngineParts.add", "Add Remote Engine…")}
    </Button>
  );
}

/** The Welcome page's remote engines: with no engine here, one on another computer still works. */
export function WelcomeRemotes() {
  const t = useT();
  const { remotes } = useEngine();
  const { pending, use } = useUseRemote();
  const checking = useRemoteCheck(remotes.length > 0);
  if (!remotes.length) return null;
  return (
    <section className="welcome-remotes" aria-labelledby="welcome-remotes-title">
      <h2 id="welcome-remotes-title" className="welcome-remotes-title">
        {t("remoteEngineParts.title", "Remote engines")}
      </h2>
      <ul className="engine-cards-list" aria-busy={checking || undefined}>
        {remotes.map((view) => (
          <RemoteCard key={view.id} view={view} isCurrent={false} connected pending={pending === view.id} onUse={() => void use(view)} />
        ))}
      </ul>
    </section>
  );
}
