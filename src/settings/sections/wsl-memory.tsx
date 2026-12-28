import { Link } from "react-aria-components";
import { useWslConfigRows } from "../../components/WslConfig";
import { onWindows } from "../../lib/wsldoctor";
import type { SettingsSection } from "../types";

export const id = "wsl-memory";
export const order = 58;

/** `.wslconfig`'s memory settings (docs/specs/w2-wsl-doctor.md). What WSL holds now is on Storage. */
export function useSection(): SettingsSection | null {
  const { rows, message, pending } = useWslConfigRows();
  if (!onWindows) return null;
  const now = {
    id: "wsl-memory-now",
    label: "What WSL holds now",
    hint: "Storage shows the memory each WSL VM holds and the distros in it, and gives the cache back with Reclaim Now.",
    keywords: "wsl memory vmmem vmmemwsl reclaim cache storage",
    render: () => (
      <Link className="link" href="/storage?wsl=memory">
        Open Storage
      </Link>
    ),
  };
  if (pending || message) {
    return { id, title: "WSL memory", rows: [{ id: "wsl-memory-reading", label: "WSL memory", hint: message ?? "Reading .wslconfig…", note: true, render: () => null }, now] };
  }
  return { id, title: "WSL memory", rows: [...rows, now] };
}
