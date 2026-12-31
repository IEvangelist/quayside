import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Ban, Circle, CircleCheck, CircleX, FilePen, FileX2, Info, LoaderCircle, RefreshCw, RotateCw, SquareTerminal, TriangleExclamationPoint, Wrench, type LucideIcon } from "lucide-react";
import { useState } from "react";
import { Dialog, Heading, Modal, ModalOverlay } from "react-aria-components";
import { useActivity } from "../lib/activity";
import { api, toEngineError, type EngineInfo, type EngineKind } from "../lib/api";
import { useEngine } from "../lib/engine";
import {
  CONTAINERS_NETWORK_KEY,
  engineNetworkApi,
  proxyTopic,
  rowAction,
  shortName,
  shownVariables,
  stateWord,
  stoppingSentence,
  type ApplyRow,
  type ChangeKind,
  type ContainersNetwork,
  type EngineChange,
  type EngineTopic,
} from "../lib/engineNetwork";
import { T, t, useT } from "../lib/i18n";
import { DiffView } from "./ai/DiffView";
import { CopyButton } from "./DetailLayout";
import { LockNote } from "./NetworkSettings";
import { Lamp, type LampSpec } from "./status";
import { Button, ConfirmDialog, DialogBody, IconButton } from "./ui";
import { SwitchControl } from "./pageControls";

/** An engine's lamp, per the Lamp Rule: a shape and a word. */
export function engineLamp(row: ApplyRow | undefined, checking: boolean): LampSpec {
  if (!row) return { tone: "info", label: t("engineNetwork.lamp.checking", "Checking"), icon: LoaderCircle, spin: true };
  const label = stateWord(row);
  if (checking) return { tone: "info", label, icon: LoaderCircle, spin: true };
  switch (row.state) {
    case "applied":
      return { tone: "ok", label, icon: CircleCheck };
    case "needsRestart":
      return { tone: "warn", label, icon: RotateCw };
    case "notApplied":
      return { tone: "warn", label, icon: TriangleExclamationPoint };
    case "readOnly":
      return row.matches === false ? { tone: "warn", label, icon: TriangleExclamationPoint } : { tone: "info", label, icon: Info };
    case "unsupported":
      return { tone: "idle", label, icon: Ban };
    case "stopped":
      return { tone: "idle", label, icon: Circle };
    case "failed":
      return { tone: "danger", label, icon: CircleX };
  }
}

const changeIcon: Record<ChangeKind, LucideIcon> = {
  write: FilePen,
  remove: FileX2,
  run: SquareTerminal,
  restart: RotateCw,
};

function Change({ change, verb = change.kind }: { change: EngineChange; verb?: ChangeKind }) {
  const Icon = changeIcon[change.kind];
  return (
    <li className="engine-change" data-kind={change.kind}>
      <Icon className="engine-change-icon" size={16} aria-hidden="true" />
      <span className="engine-change-text">
        <span className="engine-change-what">
          <T
            id="engineNetwork.change.what"
            message={{
              write: "{{#word}}Writes{{/word}} {{target}}",
              remove: "{{#word}}Removes{{/word}} {{target}}",
              run: "{{#word}}Runs{{/word}} {{target}}",
              other: "{{#word}}Restarts{{/word}} {{target}}",
            }}
            values={{
              select: verb,
              word: (text) => <span className="engine-change-word">{text}</span>,
              target: (
                <span className="mono" translate="no">
                  {change.target}
                </span>
              ),
            }}
          />
        </span>
        <span className="subtle">{change.detail}</span>
      </span>
    </li>
  );
}

/** The engine's running containers, named, when it's the one in use: they stop when it restarts. */
function useRunning(engine: EngineKind, enabled: boolean): string[] | null {
  const { active } = useEngine();
  const isActive = active?.kind === engine;
  const list = useQuery({
    queryKey: [engine, "containers"],
    queryFn: () => api.containers(engine).then((all) => all.filter((c) => !c.name.startsWith("quayside-helper-"))),
    enabled: enabled && isActive,
    staleTime: 5_000,
  });
  if (!isActive || !list.data) return null;
  return list.data.filter((c) => c.state === "running").map((c) => c.name);
}

/** Shows a fresh row everywhere that reads it. */
function useSetRow(topic: EngineTopic) {
  const client = useQueryClient();
  return (row: ApplyRow) => client.setQueryData(topic.key(row.engine), row);
}

/** "What will change": every file Quayside writes or removes and every command it runs, then Apply. */
export function EngineApplyDialog({
  row,
  topic = proxyTopic,
  isOpen,
  onOpenChange,
}: {
  row: ApplyRow;
  topic?: EngineTopic;
  isOpen: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const t = useT();
  const setRow = useSetRow(topic);
  const { notify } = useActivity();
  const [busy, setBusy] = useState<"keep" | "restart" | null>(null);
  const [error, setError] = useState<string | null>(null);
  const running = useRunning(row.engine, isOpen && row.restart);
  const changes = row.changes.filter((c) => c.kind !== "restart");
  const restart = row.changes.find((c) => c.kind === "restart");
  const apply = async (andRestart: boolean, close: () => void) => {
    setBusy(andRestart ? "restart" : "keep");
    setError(null);
    try {
      const fresh = await topic.apply(row.engine, andRestart);
      setRow(fresh);
      close();
      notify({ tone: "ok", title: t("engineNetwork.applyDialog.applied", "Applied to {{name}}", { name: fresh.name }), description: fresh.summary }, "success");
    } catch (e) {
      setError(toEngineError(e).message);
    } finally {
      setBusy(null);
    }
  };
  const asRoot = row.changes.some((c) => c.target.startsWith("/etc/") || c.target.startsWith("/usr/"));
  return (
    <ModalOverlay className="modal-overlay" isOpen={isOpen} onOpenChange={(open) => !busy && onOpenChange(open)} isDismissable={!busy}>
      <Modal className="modal modal-wide">
        <Dialog className="dialog engine-apply">
          {({ close }) => (
            <>
              <Heading slot="title" className="dialog-title">
                {t("engineNetwork.applyDialog.title", "Apply to {{name}}?", { name: row.name })}
              </Heading>
              <DialogBody>
                <p className="muted">
                  {asRoot
                    ? t("engineNetwork.applyDialog.intro.asRoot", "Quayside makes these changes as root. Nothing changes until you apply.")
                    : t("engineNetwork.applyDialog.intro.plain", "Quayside makes these changes. Nothing changes until you apply.")}
                </p>
                <ol className="engine-changes" aria-label={t("engineNetwork.applyDialog.changes", "What will change")}>
                  {changes.map((c) => (
                    <Change key={`${c.kind}:${c.target}`} change={c} />
                  ))}
                </ol>
                {row.diff && row.diff.lines.length > 0 && <DiffView file={row.diff.path} diff={row.diff.lines} />}
                {restart && row.restart && (
                  <div className="engine-restart" role="note">
                    <RotateCw className="engine-restart-icon" size={16} aria-hidden="true" />
                    <span className="engine-restart-text">
                      <span className="engine-restart-title">{t("engineNetwork.applyDialog.restart", "{{name}} restarts to read them", { name: shortName(row) })}</span>
                      <span className="subtle">{running ? stoppingSentence(running) : t("engineNetwork.restartEffect", "Its running containers stop; ones with a restart policy start again.")}</span>
                    </span>
                  </div>
                )}
                {restart && !row.restart && (
                  <ol className="engine-changes" aria-label={t("engineNetwork.applyDialog.then", "Then")}>
                    {/* Its target is the command that has the engine read its settings again. */}
                    <Change change={restart} verb="run" />
                  </ol>
                )}
                {error && (
                  <p className="field-error" role="alert">
                    {error}
                  </p>
                )}
              </DialogBody>
              <div className="dialog-actions">
                <Button autoFocus onPress={close} isDisabled={!!busy}>
                  {t("engineNetwork.applyDialog.cancel", "Cancel")}
                </Button>
                {row.restart ? (
                  <>
                    <Button isPending={busy === "keep"} isDisabled={!!busy} onPress={() => void apply(false, close)}>
                      {t("engineNetwork.applyDialog.applyOnly", "Apply Only")}
                    </Button>
                    <Button variant="primary" icon={Wrench} isPending={busy === "restart"} isDisabled={!!busy} onPress={() => void apply(true, close)}>
                      {t("engineNetwork.applyDialog.applyAndRestart", "Apply and Restart")}
                    </Button>
                  </>
                ) : (
                  <Button variant="primary" icon={Wrench} isPending={busy === "keep"} isDisabled={!!busy} onPress={() => void apply(false, close)}>
                    {t("engineNetwork.applyDialog.apply", "Apply")}
                  </Button>
                )}
              </div>
            </>
          )}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

function EngineRow({ info, topic }: { info: EngineInfo; topic: EngineTopic }) {
  const t = useT();
  const query = useQuery({ queryKey: topic.key(info.kind), queryFn: () => topic.status(info.kind, false), staleTime: 60_000, refetchOnWindowFocus: false });
  const setRow = useSetRow(topic);
  const { notify } = useActivity();
  const [checking, setChecking] = useState(false);
  const [applying, setApplying] = useState(false);
  const [restarting, setRestarting] = useState(false);
  const [confirmRestart, setConfirmRestart] = useState(false);
  const row = query.data;
  const running = useRunning(info.kind, confirmRestart);
  const action = row ? rowAction(row) : null;
  const check = async () => {
    setChecking(true);
    try {
      setRow(await topic.status(info.kind, true));
    } catch (e) {
      notify({ tone: "danger", title: t("engineNetwork.engineRow.checkFailed", "Couldn't check {{name}}", { name: info.displayName }), description: toEngineError(e).message }, "failure");
    } finally {
      setChecking(false);
    }
  };
  // A restart that stops containers is confirmed first; reading the settings again isn't.
  const restart = async () => {
    if (!row) return;
    setRestarting(true);
    try {
      const fresh = await topic.apply(row.engine, true);
      setRow(fresh);
      notify(
        {
          tone: "ok",
          title: row.restart
            ? t("engineNetwork.engineRow.restarted", "Restarted {{name}}", { name: shortName(row) })
            : t("engineNetwork.engineRow.reloaded", "{{name}} read its settings again", { name: shortName(row) }),
          description: fresh.summary,
        },
        "success",
      );
    } catch (e) {
      notify(
        {
          tone: "danger",
          title: row.restart
            ? t("engineNetwork.engineRow.restartFailed", "Couldn't restart {{name}}", { name: shortName(row) })
            : t("engineNetwork.engineRow.reloadFailed", "Couldn't update {{name}}", { name: shortName(row) }),
          description: toEngineError(e).message,
        },
        "failure",
      );
    } finally {
      setRestarting(false);
    }
  };
  const name = row?.name ?? info.displayName;
  const summary =
    row?.summary ??
    (query.error
      ? t("engineNetwork.engineRow.readFailed", "Quayside couldn't read its settings: {{error}}", { error: toEngineError(query.error).message })
      : t("engineNetwork.engineRow.reading", "Reading its settings…"));
  return (
    <li className="network-cert engine-network" data-state={row?.state ?? "checking"}>
      <span className="network-cert-text">
        <span className="engine-network-head">
          <span className="network-cert-name">{name}</span>
          <Lamp spec={engineLamp(row, checking || restarting)} />
        </span>
        <span className="subtle engine-network-summary">{summary}</span>
        {row?.elsewhere && <span className="subtle">{t("engineNetwork.engineRow.elsewhere", "Change it in {{place}}.", { place: row.elsewhere })}</span>}
        {row?.snippet && (
          <span className="engine-snippet">
            <pre className="engine-snippet-code mono" translate="no" tabIndex={0} aria-label={t("engineNetwork.engineRow.snippet.label", "The setting to add for {{name}}", { name })}>
              {row.snippet}
            </pre>
            <CopyButton
              value={row.snippet}
              label={t("engineNetwork.engineRow.snippet.copy", "Copy the setting for {{name}}", { name })}
              copied={t("engineNetwork.engineRow.snippet.copied", "Copied the setting for {{name}}", { name })}
            />
          </span>
        )}
        {row?.notes.map((note) => (
          <span key={note} className="setting-hint network-note engine-network-note">
            <Info size={14} aria-hidden="true" /> {note}
          </span>
        ))}
      </span>
      <span className="network-cert-actions">
        {action === "apply" && row && (
          <Button size="sm" icon={Wrench} onPress={() => setApplying(true)}>
            {t("engineNetwork.engineRow.apply", "Apply…")}
          </Button>
        )}
        {action === "restart" && row && row.restart && (
          <Button size="sm" icon={RotateCw} isPending={restarting} onPress={() => setConfirmRestart(true)}>
            {t("engineNetwork.engineRow.restart", "Restart {{name}}…", { name: shortName(row) })}
          </Button>
        )}
        {action === "restart" && row && !row.restart && (
          <Button size="sm" icon={RotateCw} isPending={restarting} onPress={() => void restart()}>
            {topic.reloadLabel(row)}
          </Button>
        )}
        <IconButton label={topic.checkLabel(name)} icon={RefreshCw} isDisabled={checking || restarting} onPress={() => void check()} />
      </span>
      {row && action === "apply" && <EngineApplyDialog row={row} topic={topic} isOpen={applying} onOpenChange={setApplying} />}
      {row && row.restart && (
        <ConfirmDialog
          isOpen={confirmRestart}
          onOpenChange={setConfirmRestart}
          options={{
            title: t("engineNetwork.engineRow.confirmRestart.title", "Restart {{name}}?", { name: shortName(row) }),
            body: t("engineNetwork.engineRow.confirmRestart.body", "{{name}} reads {{reads}} when it starts. {{stopping}}", {
              name: row.name,
              reads: topic.reads,
              stopping: running ? stoppingSentence(running) : t("engineNetwork.restartEffect", "Its running containers stop; ones with a restart policy start again."),
            }),
            confirmLabel: t("engineNetwork.engineRow.confirmRestart.confirm", "Restart"),
          }}
          onConfirm={() => void restart()}
        />
      )}
    </li>
  );
}

/** A row per engine on this computer: its lamp, what it uses, and Apply where Quayside can. */
export function EngineRows({ engines, topic = proxyTopic }: { engines: EngineInfo[]; topic?: EngineTopic }) {
  useT();
  const installed = engines.filter((e) => e.state.kind !== "missing");
  if (!installed.length) return <p className="setting-hint">{topic.empty}</p>;
  return (
    <ul className="network-cert-list engine-network-list" aria-label={topic.label}>
      {installed.map((e) => (
        <EngineRow key={e.kind} info={e} topic={topic} />
      ))}
    </ul>
  );
}

/** Saves a container switch and shows the result everywhere that reads it. */
function useSaveSwitch() {
  const t = useT();
  const client = useQueryClient();
  const { notify } = useActivity();
  const [busy, setBusy] = useState(false);
  const save = async (change: { proxy?: boolean; certificates?: boolean }) => {
    setBusy(true);
    try {
      client.setQueryData(CONTAINERS_NETWORK_KEY, await engineNetworkApi.saveContainers(change));
    } catch (e) {
      notify({ tone: "danger", title: t("engineNetwork.saveSwitch.failed", "Couldn't change the setting"), description: toEngineError(e).message }, "failure");
    } finally {
      setBusy(false);
    }
  };
  return { save, busy };
}

export function ContainerSwitch({ view, which }: { view: ContainersNetwork; which: "proxy" | "certificates" }) {
  const t = useT();
  const { save, busy } = useSaveSwitch();
  const locked = view.locks[which];
  const label =
    which === "proxy"
      ? t("engineNetwork.containerSwitch.proxy", "Pass the proxy to new containers")
      : t("engineNetwork.containerSwitch.certificates", "Trust added certificates in new containers");
  return (
    <div className="network-actions">
      {locked && <LockNote />}
      <SwitchControl label={label} isSelected={view[which]} isDisabled={locked || busy} onChange={(on) => void save({ [which]: on })} />
    </div>
  );
}

/** What new containers get, as a manifest of variables and the mount, with Copy. */
export function ContainerManifest({ view }: { view: ContainersNetwork }) {
  const t = useT();
  const shown = shownVariables(view);
  const lines = [...view.variables.map((v) => `${v.name}=${v.value}`)];
  return (
    <div className="container-manifest-frame" role="group" aria-label={t("engineNetwork.manifest.label", "What new containers get")}>
      <dl className="container-manifest">
        {shown.map((v) => (
          <div key={v.name} className="container-manifest-row">
            <dt className="mono" translate="no">
              {v.name}
            </dt>
            <dd className="mono" translate="no" title={v.value}>
              {v.value}
            </dd>
          </div>
        ))}
        {view.bundle && (
          <div className="container-manifest-row">
            <dt>{t("engineNetwork.manifest.mount", "Mount")}</dt>
            <dd>
              <T
                id="engineNetwork.manifest.bundle"
                message="{{bundle}} at {{path}}, read-only"
                values={{
                  bundle: (
                    <span className="mono" translate="no" title={view.bundle}>
                      {view.bundle}
                    </span>
                  ),
                  // i18n-ignore: the folder inside each container, a path.
                  path: <span className="mono">/etc/ssl/quayside</span>,
                }}
              />
            </dd>
          </div>
        )}
      </dl>
      <div className="network-actions">
        <CopyButton value={lines.join("\n")} label={t("engineNetwork.manifest.copy", "Copy the variables")} copied={t("engineNetwork.manifest.copied", "Copied the variables")} />
      </div>
    </div>
  );
}
