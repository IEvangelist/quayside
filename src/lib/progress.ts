/**
 * How far a job's progress tracks are filled. Only the Activity panel's tracks (ActivityPanel.tsx)
 * draw them, and the panel loads after startup, so this stays out of the startup bundle too.
 */
import type { PullProgress } from "./api";
import type { Transfer } from "./activity";

const phaseWeight = { queued: 0, downloading: 0.35, verifying: 0.7, extracting: 0.85, done: 1 } as const;

/**
 * How full a layer block is: downloading covers 0–70% and extracting 70–100%, driven by real byte
 * counts when the engine reports them, otherwise by a fixed weight for the phase. A pull with
 * nothing to extract (`bytesOnly`, a model's) fills by bytes alone.
 */
export function layerFill(layer: PullProgress["layers"][number], bytesOnly = false): number {
  const fraction = layer.totalBytes && layer.currentBytes != null ? Math.min(1, layer.currentBytes / layer.totalBytes) : null;
  if (fraction != null && layer.phase === "downloading") return Math.max(0.04, fraction * (bytesOnly ? 1 : 0.7));
  if (fraction != null && layer.phase === "extracting") return 0.7 + fraction * 0.3;
  return phaseWeight[layer.phase];
}

/**
 * Fraction of a pull that is complete, or null while the layer list is still unknown. A model's
 * pull (`bytesOnly`) weighs each layer by its size once every size is known, since one layer holds
 * nearly all of it.
 */
export function pullFraction(progress: PullProgress | undefined, bytesOnly = false): number | null {
  if (!progress || progress.layers.length === 0) return null;
  const sized = bytesOnly && progress.layers.every((l) => (l.totalBytes ?? 0) > 0);
  const weight = (l: PullProgress["layers"][number]) => (sized ? l.totalBytes! : 1);
  const total = progress.layers.reduce((sum, l) => sum + weight(l), 0);
  return progress.layers.reduce((sum, layer) => sum + layerFill(layer, bytesOnly) * weight(layer), 0) / total;
}

/** How far a file is written, kept under 1 until the job ends since the expected size is an estimate. Null when there's no size. */
export function transferFraction(transfer: Transfer | undefined): number | null {
  if (!transfer?.total) return null;
  return Math.min(0.99, transfer.bytes / transfer.total);
}
