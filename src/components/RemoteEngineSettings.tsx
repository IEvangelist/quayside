import { useQueryClient } from "@tanstack/react-query";
import { Check, Pencil, RefreshCw, Trash2 } from "lucide-react";
import { useState } from "react";
import { useActivity } from "../lib/activity";
import { useEngine } from "../lib/engine";
import { openAddRemote, REMOTE_KEY, remoteApi, type RemoteView } from "../lib/remoteEngines";
import { useUi } from "../lib/ui";
import { useUseRemote } from "./RemoteEngines";
import { Button, IconButton } from "./ui";

/** Settings > Remote engines' rows; loaded with the Settings page. */
/** A remote engine's buttons in Settings: Remove, Edit, then Use, the primary, rightmost. */
export function RemoteEngineActions({ view }: { view: RemoteView }) {
  const { remote } = useEngine();
  const { confirm } = useUi();
  const client = useQueryClient();
  const { notify } = useActivity();
  const { pending, use } = useUseRemote();
  const [removing, setRemoving] = useState(false);
  const inUse = remote?.id === view.id;
  const remove = async () => {
    const terminal = view.terminal ? ` and the ${view.terminal} ${view.kind === "docker" ? "Docker context" : "Podman connection"} it made for your terminal` : "";
    const ok = await confirm({
      title: `Remove ${view.name}?`,
      body: `Quayside forgets ${view.name}${terminal}. Nothing on ${view.host} changes: its containers, images and volumes stay where they are.`,
      confirmLabel: "Remove",
    });
    if (!ok) return;
    setRemoving(true);
    try {
      client.setQueryData(REMOTE_KEY, await remoteApi.remove(view.id));
      notify({ tone: "ok", title: `Removed ${view.name}` }, "success");
    } catch (e) {
      const error = e as { message: string; detail?: string | null };
      notify({ tone: "danger", title: `Couldn't remove ${view.name}`, description: error.detail ?? error.message }, "failure");
    } finally {
      setRemoving(false);
    }
  };
  return (
    <span className="remote-row-actions">
      <IconButton label={`Remove ${view.name}`} icon={Trash2} size="sm" isDisabled={inUse || removing} onPress={() => void remove()} />
      <Button size="sm" icon={Pencil} isDisabled={inUse} aria-label={`Edit ${view.name}…`} onPress={() => openAddRemote(view)}>
        Edit…
      </Button>
      {inUse ? (
        <span className="engine-card2-inuse">
          <Check size={14} aria-hidden="true" /> In use
        </span>
      ) : (
        <Button size="sm" variant="primary" aria-label={`Use ${view.name}`} isPending={pending === view.id} onPress={() => void use(view)}>
          Use
        </Button>
      )}
    </span>
  );
}

/** How a terminal reaches a remote engine, through the context or connection Quayside made. */
export function terminalCommand(view: RemoteView): string | null {
  if (!view.terminal) return null;
  return view.kind === "docker" ? `docker --context ${view.terminal} ps` : `podman --connection ${view.terminal} ps`;
}

/** Reads every remote engine's state now, for Settings' Check Now. */
export function CheckRemotesButton() {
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
          client.setQueryData(REMOTE_KEY, await remoteApi.check(true));
        } catch (e) {
          notify({ tone: "danger", title: "Couldn't check the remote engines", description: (e as { message: string }).message }, "failure");
        } finally {
          setChecking(false);
        }
      }}
    >
      Check Now
    </Button>
  );
}
