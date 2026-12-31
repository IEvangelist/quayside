import type { EngineInfo } from "../lib/api";
import { useT } from "../lib/i18n";
import { useEngineAction } from "./EngineSwitcher";
import { Button } from "./ui";

/**
 * The engine's next step as a button, for Settings, the Engines page and the welcome page. Apart from
 * EngineSwitcher, which startup loads, so it loads with them.
 */
export function EngineAction({ info, isCurrent, onDone }: { info: EngineInfo; isCurrent: boolean; onDone?: () => void }) {
  const t = useT();
  const step = useEngineAction(info, isCurrent, onDone);
  if (!step) return <span className="subtle">{t("engineSwitcher.inUse", "In use")}</span>;
  return (
    <Button size="sm" variant={step.primary ? "primary" : "default"} isPending={step.pending} onPress={step.run}>
      {step.label}
    </Button>
  );
}
