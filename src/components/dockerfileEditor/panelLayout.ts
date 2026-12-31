/**
 * Where the Dockerfile editor's bottom panel was left: open, or folded to its row of tabs, and how
 * tall it was. Every Dockerfile shares it, and it outlasts the session.
 */
export interface PanelLayout {
  open: boolean;
  /** The panel's height in CSS pixels, tabs included, once someone has sized it; without it the page picks one. */
  height?: number;
}

export const PANEL_LAYOUT_KEY = "quayside.dockerfileEditor.panel.v1";

/** The layout as it was left, or null before anyone has moved or folded the panel. */
export function readPanelLayout(): PanelLayout | null {
  try {
    const raw = localStorage.getItem(PANEL_LAYOUT_KEY);
    if (!raw) return null;
    const saved = JSON.parse(raw) as Partial<Record<keyof PanelLayout, unknown>> | null;
    if (!saved || typeof saved.open !== "boolean") return null;
    const sized = typeof saved.height === "number" && Number.isFinite(saved.height) && saved.height > 0;
    return sized ? { open: saved.open, height: Math.round(saved.height as number) } : { open: saved.open };
  } catch {
    return null;
  }
}

export function rememberPanelLayout(layout: PanelLayout) {
  try {
    localStorage.setItem(PANEL_LAYOUT_KEY, JSON.stringify(layout.height == null ? { open: layout.open } : { open: layout.open, height: Math.round(layout.height) }));
  } catch {
    // Storage that's full or switched off leaves the panel as it opens by default.
  }
}

/** The panel's height kept between the shortest it can be open and the room the editor leaves. */
export const clampPanel = (height: number, min: number, max: number) => Math.round(Math.min(Math.max(height, min), Math.max(min, max)));
