import { useActivity } from "./activity";
import { useEngine } from "./engine";
import { pluralize } from "./format";
import { useContainers } from "./queries";
import { useUi } from "./ui";

/** Confirms, restarts the active engine, reconnects, and reports the outcome. */
export function useRestartEngine() {
  const { restart, activeInfo } = useEngine();
  const { notify } = useActivity();
  const { confirm } = useUi();
  const containers = useContainers();
  const name = activeInfo?.displayName ?? "the engine";
  return async ({ title, doneDetail }: { title?: string; doneDetail?: string } = {}) => {
    const running = (containers.data ?? []).filter((c) => c.state === "running").length;
    const ok = await confirm({
      title: title ?? `Restart ${name}?`,
      body: running
        ? `${pluralize(running, "running container")} will stop. Containers with a restart policy start again on their own; others stay stopped until you start them.`
        : "Nothing is running, so nothing is interrupted.",
      confirmLabel: "Restart Engine",
    });
    if (!ok) return false;
    try {
      await restart();
      notify({ tone: "ok", title: `${name} restarted`, description: doneDetail }, "success");
      return true;
    } catch (e) {
      notify({ tone: "danger", title: `Couldn't restart ${name}`, description: (e as Error).message }, "failure");
      return false;
    }
  };
}
