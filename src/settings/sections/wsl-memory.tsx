import { Ban } from "lucide-react";
import { useNavigate } from "react-router";
import { Lamp } from "../../components/status";
import { Button } from "../../components/ui";
import { useWslConfigRows } from "../../components/WslConfig";
import { useT, type Translate } from "../../lib/i18n";
import { onWindows } from "../../lib/wsldoctor";
import type { SettingRow, SettingsSection, SettingsGroupId } from "../types";

export const id = "wsl-memory";
// After WSL distros: what WSL's VM may take of this PC's memory.
export const order = 58;
export const group: SettingsGroupId = "engines";
export const heading = (t: Translate) => t("settings.wslMemory.title", "WSL memory");

/** `.wslconfig`'s memory settings (docs/specs/w2-wsl-doctor.md). What WSL holds now is on Storage. */
export function useSection(): SettingsSection {
  const t = useT();
  const { rows, message, pending } = useWslConfigRows();
  const navigate = useNavigate();
  const title = heading(t);
  const memoryLabel = t("settings.wslMemory.memory.label", "Memory for WSL");
  const keywords = t("settings.wslMemory.keywords", "wsl memory wslconfig .wslconfig vmmem vmmemwsl ram limit reclaim cache automemoryreclaim");
  if (!onWindows) {
    return {
      id,
      title,
      rows: [
        {
          id: "wsl-memory-unavailable",
          label: memoryLabel,
          hint: t("settings.wslMemory.wslMemoryUnavailable.hint", "WSL runs only on Windows."),
          keywords,
          render: () => <Lamp spec={{ tone: "idle", label: t("settings.wslMemory.wslMemoryUnavailable.lamp", "Not available"), icon: Ban }} />,
        },
      ],
    };
  }
  const now: SettingRow = {
    id: "wsl-memory-now",
    label: t("settings.wslMemory.wslMemoryNow.label", "What WSL holds now"),
    hint: t("settings.wslMemory.wslMemoryNow.hint", "Storage shows the memory each WSL VM holds and the distros running in it, and Reclaim Now gives its cache back."),
    keywords,
    render: () => (
      <Button size="sm" onPress={() => navigate("/storage?wsl=memory")}>
        {t("settings.wslMemory.wslMemoryNow.open", "Open Storage")}
      </Button>
    ),
  };
  if (pending || message) {
    return { id, title, rows: [{ id: "wsl-memory-reading", label: memoryLabel, hint: message ?? t("settings.wslMemory.wslMemoryReading.hint", "Reading .wslconfig…"), keywords, render: () => null }, now] };
  }
  return { id, title, rows: [...rows, now] };
}
