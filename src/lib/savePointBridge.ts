import { listen } from "@tauri-apps/api/event";
import { useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";
import type { EngineKind } from "./api";
import { useActivity } from "./activity";
import { t } from "./i18n";
import { formatList } from "./lists";
import { bindListener } from "./listen";
import type { TakenEvent, Trigger } from "./savepoints";

/**
 * What the workspace needs about save points from the start: lists kept fresh when the backend
 * changes them, and the toast when Quayside takes some on its own. The rest of save points and
 * backups, in savepoints.ts, loads with the pages that show them.
 */

/** Why a save point exists, as its row says it; `mid` gives the form for the middle of a sentence, such as "before updating nginx". */
export function triggerText(trigger: Trigger, mid = false): string {
  if (mid) {
    return t(
      "savepoints.trigger.mid",
      {
        applyChanges: "before Apply Changes to {{app}}",
        imageUpdate: "before updating {{image}}",
        agent: "before {{client}} changed {{app}}",
        restore: "what was there before a restore",
        import: "what was there before an import",
        found: "found on the engine",
        other: "taken by you",
      },
      { ...trigger, select: trigger.kind },
    );
  }
  switch (trigger.kind) {
    case "manual":
      return t("savepoints.trigger.manual", "Taken by you");
    case "applyChanges":
      return t("savepoints.trigger.applyChanges", "Before Apply Changes to {{app}}", { app: trigger.app });
    case "imageUpdate":
      return t("savepoints.trigger.imageUpdate", "Before updating {{image}}", { image: trigger.image });
    case "agent":
      return t("savepoints.trigger.agent", "Before {{client}} changed {{app}}", { client: trigger.client, app: trigger.app });
    case "restore":
      return t("savepoints.trigger.restore", "What was there before a restore");
    case "import":
      return t("savepoints.trigger.import", "What was there before an import");
    case "found":
      return t("savepoints.trigger.found", "Found on the engine");
  }
}

/** The toast for save points Quayside took on its own. */
export function takenToast(e: TakenEvent): { tone: "ok" | "warn"; title: string; description?: string; href?: string } | null {
  const skipped = e.skipped.map((s) => s.reason).join(" ");
  if (e.taken.length === 0 && e.skipped.length === 0) return null;
  if (e.taken.length === 0) {
    return {
      tone: "warn",
      title: t("savepoints.taken.skipped", { one: "Save point skipped", other: "Save points skipped" }, { count: e.skipped.length }),
      description: skipped,
      href: "/settings?section=save-points",
    };
  }
  const names = e.taken.map((p) => p.volume);
  const volumes = names.length < 3 ? formatList(names) : t("savepoints.taken.volumes", "{{count}} volumes", { count: names.length });
  const restore = e.taken.length > 1 && e.group ? `restore=${encodeURIComponent(e.group)}&group=1` : `restore=${encodeURIComponent(e.taken[0].id)}`;
  // Quayside takes save points on its own before these three; any other trigger reads as its row does.
  const description = t(
    "savepoints.taken.description",
    {
      applyChanges: "Of {{volumes}}, before Apply Changes to {{app}}.",
      imageUpdate: "Of {{volumes}}, before updating {{image}}.",
      agent: "Of {{volumes}}, before {{client}} changed {{app}}.",
      other: "Of {{volumes}}, {{why}}.",
    },
    { ...e.trigger, select: e.trigger.kind, volumes, why: triggerText(e.trigger, true) },
  );
  return {
    tone: "ok",
    title: t("savepoints.taken.title", { one: "Save point taken", other: "Save points taken" }, { count: e.taken.length }),
    description: `${description}${skipped ? ` ${skipped}` : ""}`,
    href: `/volumes/${encodeURIComponent(e.taken[0].volume)}?tab=savepoints&${restore}`,
  };
}

/**
 * Keeps lists fresh when the backend changes save points or backups, and says so when Quayside
 * took save points on its own, with Restore. Mounted once, in the workspace.
 */
export function useSavePointBridge() {
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  useEffect(() => {
    const offs = [
      bindListener(
        listen<{ engine: EngineKind }>("savepoint://changed", ({ payload }) => {
          void queryClient.invalidateQueries({ queryKey: [payload.engine, "savepoints"] });
          void queryClient.invalidateQueries({ queryKey: [payload.engine, "backups"] });
          void queryClient.invalidateQueries({ queryKey: ["backup-schedules"] });
        }),
        "savepoint://changed",
      ),
      bindListener(
        listen<TakenEvent>("savepoint://taken", ({ payload }) => {
          void queryClient.invalidateQueries({ queryKey: [payload.engine, "savepoints"] });
          const toast = takenToast(payload);
          if (!toast) return;
          notify(
            {
              tone: toast.tone,
              title: toast.title,
              description: toast.description,
              action: toast.href ? { label: toast.tone === "ok" ? t("savepoints.taken.restore", "Restore…") : t("savepoints.taken.settings", "Settings"), href: toast.href } : undefined,
            },
            "info",
          );
        }),
        "savepoint://taken",
      ),
    ];
    return () => offs.forEach((off) => off());
  }, [notify, queryClient]);
}
