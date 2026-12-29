import { useQueryClient } from "@tanstack/react-query";
import { RotateCcw, Trash } from "lucide-react";
import type { ReactNode } from "react";
import { api, type EngineInfo, type ResetLevel, type ResetPreview } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useEngine } from "../lib/engine";
import { useT, type Translate } from "../lib/i18n";
import { deletedItems } from "../lib/reset";
import { useUi } from "../lib/ui";
import { ActionMenu, IconButton } from "./ui";

/** The confirmation's body: what a reset does, and for Delete Everything, each kind of thing that goes. */
export function ResetBody({ name, level, restart, deleted, keeps }: { name: string; level: ResetLevel; restart: string | null; deleted: string[]; keeps?: string }) {
  const t = useT();
  if (level === "system") {
    return (
      <>
        <p>{restart}</p>
        <p>{keeps ?? t("engineReset.body.keeps", "Running containers stop, and those with a restart policy start again. Images, containers, volumes and settings stay.")}</p>
      </>
    );
  }
  return (
    <>
      {deleted.length > 0 ? (
        <>
          <p>{t("engineReset.body.deletes", "Quayside deletes all of this from {{name}}, and it can't be brought back:", { name })}</p>
          <ul className="reset-list">
            {deleted.map((item) => (
              <li key={item}>{item}</li>
            ))}
          </ul>
        </>
      ) : (
        <p>{t("engineReset.body.nothing", "{{name}} holds no containers, images, volumes or build cache right now, so there's nothing to delete.", { name })}</p>
      )}
      {restart && <p>{t("engineReset.body.then", "Then the system resets: {{restart}}", { restart })}</p>}
    </>
  );
}

/** The two resets as a menu, for an engine or Quayside's cluster. */
export function ResetMenu({ name, onReset, isDisabled }: { name: string; onReset: (level: ResetLevel) => void; isDisabled?: boolean }) {
  const t = useT();
  const label = t("engineReset.menu.label", "Reset {{name}}", { name });
  return (
    <ActionMenu
      label={label}
      actions={[
        { id: "system", label: t("engineReset.menu.system", "Reset the System…"), icon: RotateCcw },
        { id: "everything", label: t("engineReset.menu.everything", "Delete Everything…"), icon: Trash, danger: true },
      ]}
      onAction={(id) => onReset(id as ResetLevel)}
      trigger={<IconButton size="sm" icon={RotateCcw} label={label} tooltip={t("engineReset.menu.tooltip", "Reset")} isDisabled={isDisabled} />}
    />
  );
}

function confirmOptions(t: Translate, name: string, level: ResetLevel, body: ReactNode) {
  return level === "system"
    ? { title: t("engineReset.confirm.system.title", "Reset {{name}}'s system?", { name }), body, confirmLabel: t("engineReset.confirm.system.action", "Reset System"), tone: "danger" as const }
    : { title: t("engineReset.confirm.everything.title", "Delete everything in {{name}}?", { name }), body, confirmLabel: t("engineReset.confirm.everything.action", "Delete Everything"), tone: "danger" as const };
}

/** Reset for one engine in Settings > Engines. It asks first, with what goes counted from the engine. */
export function EngineReset({ info }: { info: EngineInfo }) {
  const t = useT();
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
      notify({ tone: "danger", title: t("engineReset.checkFailed", "Couldn't check {{name}}", { name }), description: (e as { message: string }).message }, "failure");
      return;
    }
    if (level === "system" && !preview.restart) {
      notify({ tone: "info", title: t("engineReset.cantReset", "Quayside can't reset {{name}}'s system", { name }), description: preview.reason ?? undefined }, "info");
      return;
    }
    const body = <ResetBody name={name} level={level} restart={preview.restart} deleted={deletedItems(preview)} />;
    if (!(await confirm(confirmOptions(t, name, level, body)))) return;
    runTask(
      info.kind,
      level === "system" ? t("engineReset.job.system", "Reset {{name}}'s system", { name }) : t("engineReset.job.everything", "Delete everything in {{name}}", { name }),
      (jobId, onOutput) =>
        api.engineReset(info.kind, level, jobId, onOutput).finally(() => {
          void refresh();
          if (active?.kind === info.kind) void client.invalidateQueries({ queryKey: [info.kind] });
        }),
      { title: level === "system" ? t("engineReset.job.systemDone", "{{name}}'s system is reset", { name }) : t("engineReset.job.everythingDone", "{{name}} is empty", { name }), invalidate: [] },
    );
  };

  return <ResetMenu name={name} onReset={(level) => void reset(level)} />;
}
