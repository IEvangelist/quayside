import { opSupport, CONTAINER_OPS, type ContainerOp } from "./containerOps";
import type { Container, EngineInfo } from "./api";
import { t } from "./i18n";

/** The command palette's rename, duplicate, commit and export commands, loaded with it. */

/** The container whose page is open, from the route: `/containers/<id>`. */
export function containerOnScreen(pathname: string): string | null {
  const match = /^\/containers\/([^/]+)$/.exec(pathname);
  return match ? decodeURIComponent(match[1]) : null;
}

/**
 * The palette's commands for container ops: every op for the container whose page is open, and
 * for the others only once something is typed, so the palette stays short when it opens. Ops the
 * engine can't do are left out.
 */
export function paletteOps(
  containers: readonly Container[],
  onScreen: string | null,
  typed: boolean,
  info: EngineInfo | undefined,
): { op: ContainerOp; container: Container; label: string }[] {
  const ops = CONTAINER_OPS.filter((op) => opSupport(info, op).ok);
  const shown = containers.filter((c) => typed || c.id === onScreen || c.name === onScreen || (!!onScreen && c.id.startsWith(onScreen)));
  return shown.flatMap((container) =>
    ops.map((op) => ({
      op,
      container,
      label: t(
        "containerOps.palette.label",
        { rename: "Rename {{name}}…", duplicate: "Duplicate {{name}}…", commit: "Commit {{name}} to an Image…", other: "Export {{name}}'s Filesystem…" },
        { select: op, name: container.name },
      ),
    })),
  );
}
