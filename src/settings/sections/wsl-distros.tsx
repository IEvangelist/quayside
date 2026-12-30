import { Ban, Info } from "lucide-react";
import { useNavigate } from "react-router";
import { MissingDistro, NoDistros, WslDistroRow } from "../../components/WslDistros";
import { Lamp } from "../../components/status";
import { Button } from "../../components/ui";
import { useDockerApi } from "../../lib/dockerApi";
import { useT, type Translate } from "../../lib/i18n";
import { useWslDistros } from "../../lib/wslIntegration";
import type { SettingRow, SettingsSection, SettingsGroupId } from "../types";

export const id = "wsl-distros";
// Right after Engines: where Docker in each distro goes.
export const order = 55;
export const group: SettingsGroupId = "engines";
export const heading = (t: Translate) => t("settings.wslDistros.title", "WSL distros");

/** Settings > WSL distros: Docker inside each WSL distro, turned on one at a time. */
export function useSection(): SettingsSection {
  const t = useT();
  const overview = useWslDistros();
  const dockerApi = useDockerApi().data;
  const navigate = useNavigate();
  const data = overview.data;
  const rows: SettingRow[] = [];
  const title = heading(t);
  const keywords = t("settings.wslDistros.keywords", "wsl distro distros linux ubuntu debian fedora alpine docker relay socket context docker_host testcontainers interop integration");
  const dockerInside = t("settings.wslDistros.wslDistrosAbout.label", "Docker inside WSL distros");

  if (!data) {
    rows.push({
      id: "wsl-distros-loading",
      label: title,
      hint: overview.error
        ? t("settings.wslDistros.wslDistrosLoading.error", "Couldn't list WSL's distros: {{error}}", { error: (overview.error as { message?: string }).message ?? String(overview.error) })
        : t("settings.wslDistros.wslDistrosLoading.hint", "Reading WSL's distros…"),
      keywords,
      render: () =>
        overview.error ? (
          <Button size="sm" onPress={() => void overview.refetch()}>
            {t("settings.wslDistros.wslDistrosLoading.retry", "Try Again")}
          </Button>
        ) : null,
    });
    return { id, title, rows };
  }

  if (data.unavailable) {
    rows.push({
      id: "wsl-distros-unavailable",
      label: dockerInside,
      hint: data.unavailable,
      keywords,
      render: () => <Lamp spec={{ tone: "idle", label: t("settings.wslDistros.wslDistrosUnavailable.lamp", "Not available"), icon: Ban }} />,
    });
    return { id, title, rows };
  }

  rows.push({
    id: "wsl-distros-about",
    label: dockerInside,
    hint: t(
      "settings.wslDistros.wslDistrosAbout.hint",
      "Turn a distro on, and docker, Docker Compose and Testcontainers in it reach the engine selected in Quayside. Quayside lists each change before it makes it, and turning the distro off undoes them.",
    ),
    keywords,
    note: true,
    render: () => null,
  });
  if (dockerApi && !dockerApi.enabled && data.distros.some((d) => d.enabled)) {
    rows.push({
      id: "wsl-distros-api-off",
      label: t("settings.wslDistros.wslDistrosApiOff.label", "Docker API is off"),
      hint: t("settings.wslDistros.wslDistrosApiOff.hint", "Distros reach Quayside through its Docker API, which is off, so Docker in them gets an error until you turn it on."),
      keywords: `${keywords} ${t("settings.wslDistros.wslDistrosApiOff.keywords", "docker api off")}`,
      render: () => (
        <Button size="sm" onPress={() => navigate("/settings?section=docker-api")}>
          {t("settings.wslDistros.wslDistrosApiOff.open", "Docker API Settings")}
        </Button>
      ),
    });
  }
  if (data.fastPath) {
    rows.push({
      id: "wsl-distros-fast-path",
      label: t("settings.wslDistros.wslDistrosFastPath.label", "Straight to Docker Engine"),
      hint: t(
        "settings.wslDistros.wslDistrosFastPath.hint",
        "Docker Engine in {{distro}} is the engine, so Quayside shares its socket at /mnt/wsl/quayside/docker.sock, and WSL 2 distros whose user can open it reach it there directly. Those calls aren't in Quayside's call log.",
        { distro: data.fastPath },
      ),
      keywords: `${keywords} ${t("settings.wslDistros.wslDistrosFastPath.keywords", "fast path mnt wsl call log direct")}`,
      render: () => <Lamp spec={{ tone: "info", label: t("settings.wslDistros.wslDistrosFastPath.lamp", "Direct"), icon: Info }} />,
    });
  }
  if (data.distros.length === 0) {
    const none = t("settings.wslDistros.wslDistrosNone.label", "No WSL distros yet");
    rows.push({ id: "wsl-distros-none", label: none, hint: none, keywords, bare: true, render: () => <NoDistros /> });
  }
  for (const distro of data.distros) {
    rows.push({
      id: `wsl-distro-${distro.name}`,
      label: distro.name,
      hint: distro.enabled ? t("settings.wslDistros.wslDistro.on", "On") : t("settings.wslDistros.wslDistro.off", "Off"),
      keywords: `${keywords} ${distro.default ? t("settings.wslDistros.wslDistro.keywords", "default") : ""}`,
      bare: true,
      render: () => <WslDistroRow distro={distro} overview={data} />,
    });
  }
  for (const name of data.missing) {
    rows.push({
      id: `wsl-distro-missing-${name}`,
      label: name,
      hint: t("settings.wslDistros.wslDistroMissing.hint", "WSL no longer has this distro, though Quayside still lists Docker in it as turned on. Forget it to drop it from the list."),
      keywords: `${keywords} ${t("settings.wslDistros.wslDistroMissing.keywords", "missing removed unregistered forget")}`,
      render: () => <MissingDistro name={name} />,
    });
  }
  return { id, title, rows };
}
