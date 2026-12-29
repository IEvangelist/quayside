import { useActivity } from "./activity";
import { useEngine } from "./engine";
import { t } from "./i18n";
import { useContainers } from "./queries";
import { useUi } from "./ui";

/** Confirms, restarts the active engine, reconnects, and reports the outcome. */
export function useRestartEngine() {
  const { restart, activeInfo } = useEngine();
  const { notify } = useActivity();
  const { confirm } = useUi();
  const containers = useContainers();
  return async ({ title, doneDetail }: { title?: string; doneDetail?: string } = {}) => {
    const name = activeInfo?.displayName ?? t("restartEngine.name.fallback", "the engine");
    const running = (containers.data ?? []).filter((c) => c.state === "running").length;
    const ok = await confirm({
      title: title ?? t("restartEngine.confirm.title", "Restart {{name}}?", { name }),
      body: running
        ? `${t("restartEngine.confirm.stops", { one: "{{count}} running container will stop.", other: "{{count}} running containers will stop." }, { count: running })} ${t(
            "restartEngine.confirm.restartPolicy",
            "Containers with a restart policy start again on their own; others stay stopped until you start them.",
          )}`
        : t("restartEngine.confirm.nothingRunning", "Nothing is running, so nothing is interrupted."),
      confirmLabel: t("restartEngine.confirm.button", "Restart Engine"),
    });
    if (!ok) return false;
    try {
      await restart();
      notify({ tone: "ok", title: t("restartEngine.done.title", "{{name}} restarted", { name }), description: doneDetail }, "success");
      return true;
    } catch (e) {
      notify({ tone: "danger", title: t("restartEngine.failed.title", "Couldn't restart {{name}}", { name }), description: (e as Error).message }, "failure");
      return false;
    }
  };
}
