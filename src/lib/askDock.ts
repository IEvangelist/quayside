import { isRecord, readJson, writeJson } from "./storage";

/** How Ask Quayside's dock was last laid out: its width in rem (so it follows the Text size setting) and whether it filled the window. */
export interface AskDockLayout {
  width: number;
  full: boolean;
}

export const ASK_DOCK_KEY = "quayside.askDock.v1";
export const DOCK_DEFAULT_REM = 26;
export const DOCK_MIN_REM = 20;
/** How much Wider and Narrower in the dock's width menu change it, as Shift and an arrow key on its edge do. */
export const DOCK_STEP_REM = 4;

const DEFAULT_LAYOUT: AskDockLayout = { width: DOCK_DEFAULT_REM, full: false };

export function savedDockLayout(): AskDockLayout {
  const saved = readJson<unknown>(ASK_DOCK_KEY, null, isRecord);
  if (!isRecord(saved)) return DEFAULT_LAYOUT;
  const width = typeof saved.width === "number" && Number.isFinite(saved.width) && saved.width > 0 ? Math.max(DOCK_MIN_REM, saved.width) : DOCK_DEFAULT_REM;
  return { width, full: saved.full === true };
}

export function saveDockLayout(layout: AskDockLayout) {
  writeJson(ASK_DOCK_KEY, { width: Math.round(layout.width * 100) / 100, full: layout.full });
}

/** The width the dock gets: what was asked for, within the room there is, and never narrower than it can be used. */
export function clampDockWidth(rem: number, roomRem: number): number {
  return Math.max(DOCK_MIN_REM, Math.min(rem, roomRem));
}
