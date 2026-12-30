import { useQueryClient } from "@tanstack/react-query";
import { Check, Pencil, RefreshCw, Trash2 } from "lucide-react";
import { useState } from "react";
import { useActivity } from "../lib/activity";
import { call } from "../lib/api";
import { useEngine } from "../lib/engine";
import { T, useT } from "../lib/i18n";
import { checkRemotes, openAddRemote, REMOTE_KEY, type RemoteOverview, type RemoteView } from "../lib/remoteEngines";
import { useUi } from "../lib/ui";
import { useUseRemote } from "./RemoteEngines";
import { Button, IconButton } from "./ui";

/** Settings > Remote engines' rows; loaded with the Settings page. */
/** A remote engine's buttons in Settings: Remove, Edit, then Use, the primary, rightmost. */
export function RemoteEngineActions({ view }: { view: RemoteView }) {
  const t = useT();
  const { remote } = useEngine();
  const { confirm } = useUi();
  const client = useQueryClient();
  const { notify } = useActivity();
  const { pending, use } = useUseRemote();
  const [removing, setRemoving] = useState(false);
  const inUse = remote?.id === view.id;
  const remove = async () => {
    const ok = await confirm({
      title: t("remoteEngineSettings.remove.title", "Remove {{name}}?", { name: view.name }),
      body: t(
        "remoteEngineSettings.remove.body",
        {
          docker: "Quayside forgets {{name}} and the {{terminal}} Docker context it made for your terminal. Nothing on {{host}} changes: its containers, images and volumes stay where they are.",
          podman: "Quayside forgets {{name}} and the {{terminal}} Podman connection it made for your terminal. Nothing on {{host}} changes: its containers, images and volumes stay where they are.",
          other: "Quayside forgets {{name}}. Nothing on {{host}} changes: its containers, images and volumes stay where they are.",
        },
        { select: !view.terminal ? "none" : view.kind === "docker" ? "docker" : "podman", name: view.name, terminal: view.terminal ?? "", host: view.host },
      ),
      confirmLabel: t("remoteEngineSettings.remove.confirm", "Remove"),
    });
    if (!ok) return;
    setRemoving(true);
    try {
      client.setQueryData(REMOTE_KEY, await call<RemoteOverview>("remote_engine_remove", { id: view.id }));
      notify({ tone: "ok", title: t("remoteEngineSettings.remove.done", "Removed {{name}}", { name: view.name }) }, "success");
    } catch (e) {
      const error = e as { message: string; detail?: string | null };
      notify({ tone: "danger", title: t("remoteEngineSettings.remove.failed", "Couldn't remove {{name}}", { name: view.name }), description: error.detail ?? error.message }, "failure");
    } finally {
      setRemoving(false);
    }
  };
  return (
    <span className="remote-row-actions">
      <IconButton label={t("remoteEngineSettings.remove.label", "Remove {{name}}", { name: view.name })} icon={Trash2} size="sm" isDisabled={inUse || removing} onPress={() => void remove()} />
      <Button size="sm" icon={Pencil} isDisabled={inUse} aria-label={t("remoteEngineSettings.edit.label", "Edit {{name}}…", { name: view.name })} onPress={() => openAddRemote(view)}>
        {t("remoteEngineSettings.edit.button", "Edit…")}
      </Button>
      {inUse ? (
        <span className="engine-card2-inuse">
          <Check size={14} aria-hidden="true" /> {t("remoteEngineSettings.inUse", "In use")}
        </span>
      ) : (
        <Button size="sm" variant="primary" isPending={pending === view.id} onPress={() => void use(view)}>
          <T id="remoteEngineSettings.use.label" message="Use {{#more}}{{name}}{{/more}}" values={{ more: (rest) => <span className="visually-hidden">{rest}</span>, name: view.name }} />
        </Button>
      )}
    </span>
  );
}

/** How a terminal reaches a remote engine, through the context or connection Quayside made. */
export function terminalCommand(view: RemoteView): string | null {
  if (!view.terminal) return null;
  // i18n-ignore: shell commands
  return view.kind === "docker" ? `docker --context ${view.terminal} ps` : `podman --connection ${view.terminal} ps`;
}

/** Reads every remote engine's state now, for Settings' Check Now. */
export function CheckRemotesButton() {
  const t = useT();
  const client = useQueryClient();
  const { notify } = useActivity();
  const [checking, setChecking] = useState(false);
  return (
    <Button
      size="sm"
      variant="quiet"
      icon={RefreshCw}
      isPending={checking}
      onPress={async () => {
        setChecking(true);
        try {
          await checkRemotes(client, true);
        } catch (e) {
          notify({ tone: "danger", title: t("remoteEngineSettings.check.failed", "Couldn't check the remote engines"), description: (e as { message: string }).message }, "failure");
        } finally {
          setChecking(false);
        }
      }}
    >
      {t("remoteEngineSettings.check.button", "Check Now")}
    </Button>
  );
}
