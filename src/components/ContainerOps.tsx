import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { CopyPlus, FolderArchive, LayersPlus, PencilLine } from "lucide-react";
import { lazy, Suspense, useCallback, useEffect, useState } from "react";
import type { Container, EngineInfo } from "../lib/api";
import { useActivity } from "../lib/activity";
import { closeContainerOp, CONTAINER_OPS, exportFileName, OP_LABELS, opSupport, opsApi, openContainerOp, useOpenContainerOp, type ContainerOp } from "../lib/containerOps";
import { useEngine } from "../lib/engine";
import { t, useT } from "../lib/i18n";
import { useUi } from "../lib/ui";
import type { IconType, MenuAction } from "./ui";

/** Rename, duplicate, commit and export (docs/specs/w1-container-ops.md) for the row menu, the detail header and the palette. */

export const OP_ICONS: Record<ContainerOp, IconType> = { rename: PencilLine, duplicate: CopyPlus, commit: LayersPlus, export: FolderArchive };

/** The ops as menu items. One the engine can't do stays in the menu, disabled, and names the engine. */
export function containerOpsMenu(info: EngineInfo | undefined, separatorBefore = true): MenuAction[] {
  return CONTAINER_OPS.map((op, i) => {
    const support = opSupport(info, op);
    return {
      id: op,
      label: OP_LABELS[op],
      icon: OP_ICONS[op],
      separatorBefore: separatorBefore && i === 0,
      disabled: !support.ok,
      hint: support.ok ? undefined : info?.displayName != null ? t("containerOps.opsMenu.notOn", "Not on {{engine}}", { engine: info.displayName }) : t("containerOps.opsMenu.notOnThisEngine", "Not on this engine"),
    };
  });
}

/** Opens the op a menu item names for `c`; false when `id` isn't one of them. */
export function runContainerOp(c: Container, id: string): boolean {
  if (!(CONTAINER_OPS as readonly string[]).includes(id)) return false;
  openContainerOp(id as ContainerOp, c);
  return true;
}

const ContainerOpsDialogs = lazy(() => import("./ContainerOpsDialogs"));

/**
 * Answers `openContainerOp` from anywhere. Export goes straight to the save dialog and runs in
 * Activity; Rename, Duplicate and Commit open their dialogs, which load the first time one opens
 * and stay mounted after, so closing animates.
 */
export function ContainerOpsHost() {
  const opened = useOpenContainerOp();
  const [loaded, setLoaded] = useState(false);
  const exportFiles = useExportFiles();
  useEffect(() => {
    if (!opened) return;
    if (opened.op === "export") {
      closeContainerOp();
      void exportFiles(opened.container);
    } else {
      setLoaded(true);
    }
  }, [opened, exportFiles]);
  if (!loaded) return null;
  return (
    <Suspense fallback={null}>
      <ContainerOpsDialogs />
    </Suspense>
  );
}

/** Asks where to save, then streams the container's files there as an Activity job with byte progress and Cancel. */
function useExportFiles() {
  const t = useT();
  const engine = useEngine().active?.kind;
  const { runTask } = useActivity();
  const { setActivityOpen } = useUi();
  return useCallback(
    async (c: Container) => {
      if (!engine) return;
      const { save } = await import("@tauri-apps/plugin-dialog");
      const chosen = await save({ title: t("containerOps.exportFiles.dialogTitle", "Export {{name}}'s Files", { name: c.name }), defaultPath: exportFileName(c), filters: [{ name: t("containerOps.exportFiles.filter", "Tar archive"), extensions: ["tar"] }] });
      if (!chosen) return;
      const path = /\.tar$/i.test(chosen) ? chosen : `${chosen}.tar`;
      runTask(engine, t("containerOps.exportFiles.task", "Export {{name}}", { name: c.name }), (jobId, _onOutput, onTransfer) => opsApi.exportFiles(engine, c.id, path, jobId, onTransfer), {
        title: t("containerOps.exportFiles.done", "Exported {{name}}", { name: c.name }),
        action: { label: t("containerOps.exportFiles.showInFolder", "Show in Folder"), run: () => void revealItemInDir(path) },
        invalidate: [],
      });
      setActivityOpen(true);
    },
    [engine, runTask, setActivityOpen, t],
  );
}
