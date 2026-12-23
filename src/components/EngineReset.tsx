import { useQueryClient } from "@tanstack/react-query";
import { RotateCcw, Trash } from "lucide-react";
import type { ReactNode } from "react";
import { api, type EngineInfo, type ResetLevel, type ResetPreview } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useEngine } from "../lib/engine";
import { deletedItems } from "../lib/reset";
import { useUi } from "../lib/ui";
import { ActionMenu, IconButton } from "./ui";

const KEEPS = "Running containers stop, and those with a restart policy start again. Images, containers, volumes and settings stay.";

/** The confirmation's body: what a reset does, and for Delete Everything, each kind of thing that goes. */
export function ResetBody({ name, level, restart, deleted, keeps = KEEPS }: { name: string; level: ResetLevel; restart: string | null; deleted: string[]; keeps?: string }) {
  if (level === "system") {
    return (
      <>
        <p>{restart}</p>
        <p>{keeps}</p>
      </>
    );
  }
  return (
    <>
      {deleted.length > 0 ? (
        <>
          <p>Quayside deletes all of this from {name}, and it can't be brought back:</p>
          <ul className="reset-list">
            {deleted.map((item) => (
              <li key={item}>{item}</li>
            ))}
          </ul>
        </>
      ) : (
        <p>{name} holds no containers, images, volumes or build cache right now, so there's nothing to delete.</p>
      )}
      {restart && <p>Then the system resets: {restart}</p>}
    </>
  );
}

/** The two resets as a menu, for an engine or Quayside's cluster. */
export function ResetMenu({ name, onReset, isDisabled }: { name: string; onReset: (level: ResetLevel) => void; isDisabled?: boolean }) {
  return (
    <ActionMenu
      label={`Reset ${name}`}
      actions={[
        { id: "system", label: "Reset the System…", icon: RotateCcw },
        { id: "everything", label: "Delete Everything…", icon: Trash, danger: true },
      ]}
      onAction={(id) => onReset(id as ResetLevel)}
      trigger={<IconButton size="sm" icon={RotateCcw} label={`Reset ${name}`} tooltip="Reset" isDisabled={isDisabled} />}
    />
  );
}

function confirmOptions(name: string, level: ResetLevel, body: ReactNode) {
  return level === "system"
    ? { title: `Reset ${name}'s system?`, body, confirmLabel: "Reset System", tone: "danger" as const }
    : { title: `Delete everything in ${name}?`, body, confirmLabel: "Delete Everything", tone: "danger" as const };
}

/** Reset for one engine in Settings > Engines. It asks first, with what goes counted from the engine. */
export function EngineReset({ info }: { info: EngineInfo }) {
  const { confirm } = useUi();
  const { runTask, notify } = useActivity();
  const { refresh, active } = useEngine();
  const client = useQueryClient();
  const name = info.displayName;
  if (info.state.kind !== "ready" || info.kind === "apple") return null;

  const reset = async (level: ResetLevel) => {
    let preview: ResetPreview;
    try {
      preview = await api.engineResetPreview(info.kind);
    } catch (e) {
      notify({ tone: "danger", title: `Couldn't check ${name}`, description: (e as { message: string }).message }, "failure");
      return;
    }
    if (level === "system" && !preview.restart) {
      notify({ tone: "info", title: `Quayside can't reset ${name}'s system`, description: preview.reason ?? undefined }, "info");
      return;
    }
    const body = <ResetBody name={name} level={level} restart={preview.restart} deleted={deletedItems(preview)} />;
    if (!(await confirm(confirmOptions(name, level, body)))) return;
    runTask(
      info.kind,
      level === "system" ? `Reset ${name}'s system` : `Delete everything in ${name}`,
      (jobId, onOutput) =>
        api.engineReset(info.kind, level, jobId, onOutput).finally(() => {
          void refresh();
          if (active?.kind === info.kind) void client.invalidateQueries({ queryKey: [info.kind] });
        }),
      { title: level === "system" ? `${name}'s system is reset` : `${name} is empty`, invalidate: [] },
    );
  };

  return <ResetMenu name={name} onReset={(level) => void reset(level)} />;
}
