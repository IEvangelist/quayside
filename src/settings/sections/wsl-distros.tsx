import { Ban, Info } from "lucide-react";
import { useNavigate } from "react-router";
import { MissingDistro, NoDistros, WslDistroRow } from "../../components/WslDistros";
import { Lamp } from "../../components/status";
import { Button } from "../../components/ui";
import { useDockerApi } from "../../lib/dockerApi";
import { useWslDistros } from "../../lib/wslIntegration";
import type { SettingRow, SettingsSection } from "../types";

export const id = "wsl-distros";
// Right after Engines: where Docker in each distro goes.
export const order = 55;

const KEYWORDS = "wsl distro distros linux ubuntu debian fedora alpine docker relay socket context docker_host testcontainers interop integration";

/** Settings > WSL distros: Docker inside each WSL distro, turned on one at a time. */
export function useSection(): SettingsSection {
  const overview = useWslDistros();
  const dockerApi = useDockerApi().data;
  const navigate = useNavigate();
  const data = overview.data;
  const rows: SettingRow[] = [];

  if (!data) {
    rows.push({
      id: "wsl-distros-loading",
      label: "WSL distros",
      hint: overview.error ? `Couldn't list WSL's distros: ${(overview.error as { message?: string }).message ?? String(overview.error)}` : "Reading WSL's distros…",
      keywords: KEYWORDS,
      render: () =>
        overview.error ? (
          <Button size="sm" onPress={() => void overview.refetch()}>
            Try Again
          </Button>
        ) : null,
    });
    return { id, title: "WSL distros", rows };
  }

  if (data.unavailable) {
    rows.push({
      id: "wsl-distros-unavailable",
      label: "Docker inside WSL distros",
      hint: data.unavailable,
      keywords: KEYWORDS,
      render: () => <Lamp spec={{ tone: "idle", label: "Not available", icon: Ban }} />,
    });
    return { id, title: "WSL distros", rows };
  }

  rows.push({
    id: "wsl-distros-about",
    label: "Docker inside WSL distros",
    hint: "Turn a distro on, and docker, Docker Compose and Testcontainers in it reach the engine selected in Quayside. Quayside lists each change before it makes it, and turning the distro off undoes them.",
    keywords: KEYWORDS,
    note: true,
    render: () => null,
  });
  if (dockerApi && !dockerApi.enabled && data.distros.some((d) => d.enabled)) {
    rows.push({
      id: "wsl-distros-api-off",
      label: "Docker API is off",
      hint: "Distros reach Quayside through its Docker API, which is off, so Docker in them gets an error until you turn it on.",
      keywords: `${KEYWORDS} docker api off`,
      render: () => (
        <Button size="sm" onPress={() => navigate("/settings?section=docker-api")}>
          Docker API Settings
        </Button>
      ),
    });
  }
  if (data.fastPath) {
    rows.push({
      id: "wsl-distros-fast-path",
      label: "Straight to Docker Engine",
      hint: `Docker Engine in ${data.fastPath} is the engine, so Quayside shares its socket at /mnt/wsl/quayside/docker.sock, and WSL 2 distros whose user can open it reach it there directly. Those calls aren't in Quayside's call log.`,
      keywords: `${KEYWORDS} fast path mnt wsl call log direct`,
      render: () => <Lamp spec={{ tone: "info", label: "Direct", icon: Info }} />,
    });
  }
  if (data.distros.length === 0) {
    rows.push({ id: "wsl-distros-none", label: "No WSL distros yet", hint: "No WSL distros yet", keywords: KEYWORDS, bare: true, render: () => <NoDistros /> });
  }
  for (const distro of data.distros) {
    rows.push({
      id: `wsl-distro-${distro.name}`,
      label: distro.name,
      hint: distro.enabled ? "On" : "Off",
      keywords: `${KEYWORDS} ${distro.default ? "default" : ""}`,
      bare: true,
      render: () => <WslDistroRow distro={distro} overview={data} />,
    });
  }
  for (const name of data.missing) {
    rows.push({
      id: `wsl-distro-missing-${name}`,
      label: name,
      hint: "WSL no longer has this distro, though Quayside still lists Docker in it as turned on. Forget it to drop it from the list.",
      keywords: `${KEYWORDS} missing removed unregistered forget`,
      render: () => <MissingDistro name={name} />,
    });
  }
  return { id, title: "WSL distros", rows };
}
