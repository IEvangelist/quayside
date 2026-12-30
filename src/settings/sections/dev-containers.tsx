import { RefreshCw } from "lucide-react";
import { ToolChecks } from "../../components/DevContainerParts";
import { Button, SkeletonRows } from "../../components/ui";
import { useDevTools } from "../../lib/devcontainers";
import { useT, type Translate } from "../../lib/i18n";
import type { SettingsSection, SettingsGroupId } from "../types";

export const id = "dev-containers";
export const order = 83;
export const group: SettingsGroupId = "developer";
export const heading = (t: Translate) => t("settings.devContainers.title", "Dev containers");

/** What Rebuild and Open in VS Code need, as a checklist, with Check Again. */
function DevTools() {
  const t = useT();
  const tools = useDevTools();
  if (tools.isPending) return <SkeletonRows rows={3} label={t("settings.devContainers.tools.checking", "Checking for the Dev Container CLI and VS Code")} />;
  if (!tools.data) return <p className="setting-hint">{tools.error?.message ?? t("settings.devContainers.tools.failed", "Quayside couldn't check.")}</p>;
  return (
    <div className="devc-settings">
      <ToolChecks tools={tools.data} label={t("settings.devContainers.tools.list", "What dev containers use")} code />
      <span>
        <Button size="sm" variant="quiet" icon={RefreshCw} isPending={tools.isFetching} onPress={() => void tools.refetch()}>
          {t("settings.devContainers.tools.checkAgain", "Check Again")}
        </Button>
      </span>
    </div>
  );
}

export function useSection(): SettingsSection {
  const t = useT();
  return {
    id,
    title: heading(t),
    rows: [
      {
        id: "devcontainer-tools",
        label: t("settings.devContainers.tools.label", "Rebuild and Open in VS Code"),
        hint: t(
          "settings.devContainers.tools.hint",
          "Dev containers from VS Code show on the Apps page. Rebuild runs the Dev Container CLI, the tool VS Code uses, against the engine Quayside uses; Open in VS Code needs VS Code with the Dev Containers extension.",
        ),
        keywords: t("settings.devContainers.tools.keywords", "dev container devcontainer devcontainers cli npm node nodejs vs code visual studio code rebuild open docker api"),
        wide: true,
        render: () => <DevTools />,
      },
    ],
  };
}
