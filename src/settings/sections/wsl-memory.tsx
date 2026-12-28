import { Ban } from "lucide-react";
import { useNavigate } from "react-router";
import { Lamp } from "../../components/status";
import { Button } from "../../components/ui";
import { useWslConfigRows } from "../../components/WslConfig";
import { onWindows } from "../../lib/wsldoctor";
import type { SettingRow, SettingsSection } from "../types";

export const id = "wsl-memory";
// After WSL distros: what WSL's VM may take of this PC's memory.
export const order = 58;

const KEYWORDS = "wsl memory wslconfig .wslconfig vmmem vmmemwsl ram limit reclaim cache automemoryreclaim";

/** `.wslconfig`'s memory settings (docs/specs/w2-wsl-doctor.md). What WSL holds now is on Storage. */
export function useSection(): SettingsSection {
  const { rows, message, pending } = useWslConfigRows();
  const navigate = useNavigate();
  if (!onWindows) {
    return {
      id,
      title: "WSL memory",
      rows: [{ id: "wsl-memory-unavailable", label: "Memory for WSL", hint: "WSL runs only on Windows.", keywords: KEYWORDS, render: () => <Lamp spec={{ tone: "idle", label: "Not available", icon: Ban }} /> }],
    };
  }
  const now: SettingRow = {
    id: "wsl-memory-now",
    label: "What WSL holds now",
    hint: "Storage shows the memory each WSL VM holds and the distros running in it, and Reclaim Now gives its cache back.",
    keywords: KEYWORDS,
    render: () => (
      <Button size="sm" onPress={() => navigate("/storage?wsl=memory")}>
        Open Storage
      </Button>
    ),
  };
  if (pending || message) {
    return { id, title: "WSL memory", rows: [{ id: "wsl-memory-reading", label: "Memory for WSL", hint: message ?? "Reading .wslconfig…", keywords: KEYWORDS, render: () => null }, now] };
  }
  return { id, title: "WSL memory", rows: [...rows, now] };
}
