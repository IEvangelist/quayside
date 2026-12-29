import { FileCode, RotateCcw, ServerCog, Snowflake } from "lucide-react";
import type { Container, EngineInfo } from "../../lib/api";
import { t } from "../../lib/i18n";
import { podmanSupport, shortReason, type QuadletStatus } from "../../lib/podman";
import { openPodmanDialog } from "../../lib/podmanOpen";
import type { MenuAction } from "../ui";

/**
 * Podman's actions in a container's More menu: Kubernetes YAML, a systemd unit, checkpoint and
 * restore. On another engine there are none; on a Podman that can't do one, it stays in the menu,
 * disabled, saying why in a few words.
 */
export function podmanMenu(info: EngineInfo | undefined, container: Container, quadlet: QuadletStatus | undefined): MenuAction[] {
  if (info?.kind !== "podman") return [];
  const kube = podmanSupport(info, "kubeGenerate");
  const unit = podmanSupport(info, "quadlet");
  const unitReason = !unit.ok ? unit.reason : quadlet?.support === "unsupported" ? quadlet.reason : null;
  const checkpoint = podmanSupport(info, "checkpoint");
  const running = container.state === "running";
  return [
    {
      id: "podman-kube",
      label: t("podmanMenu.kube.label", "Generate Kubernetes YAML…"),
      icon: FileCode,
      separatorBefore: true,
      disabled: !kube.ok,
      hint: kube.ok ? undefined : shortReason(info, kube.reason),
    },
    {
      id: "podman-quadlet",
      label: t("podmanMenu.quadlet.label", "Run as systemd Service…"),
      icon: ServerCog,
      disabled: !!unitReason,
      hint: unitReason ? shortReason(info, unitReason) : undefined,
    },
    {
      id: "podman-checkpoint",
      label: t("podmanMenu.checkpoint.label", "Checkpoint…"),
      icon: Snowflake,
      disabled: !checkpoint.ok || !running,
      hint: !checkpoint.ok ? shortReason(info, checkpoint.reason) : running ? undefined : t("podmanMenu.checkpoint.notRunning", "Not running"),
    },
    {
      id: "podman-restore",
      label: t("podmanMenu.restore.label", "Restore…"),
      icon: RotateCcw,
      disabled: !checkpoint.ok,
      hint: checkpoint.ok ? undefined : shortReason(info, checkpoint.reason),
    },
  ];
}

/** Opens the dialog a Podman menu item names for `container`; false when `id` isn't one of them. */
export function runPodmanAction(container: Container, id: string): boolean {
  switch (id) {
    case "podman-kube":
      openPodmanDialog({ kind: "generate", names: [container.id], title: container.name });
      return true;
    case "podman-quadlet":
      openPodmanDialog({ kind: "quadlet", container });
      return true;
    case "podman-checkpoint":
      openPodmanDialog({ kind: "checkpoint", container });
      return true;
    case "podman-restore":
      openPodmanDialog({ kind: "restore", container });
      return true;
    default:
      return false;
  }
}
