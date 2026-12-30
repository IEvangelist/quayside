/**
 * Calls Quayside made in the background (docs/specs/retro-0.12.md#retro-diagnostics). The demo sends
 * its telemetry to the Aspire dashboard with metrics on, so its call log holds what metrics export
 * read itself: images and volumes every 5 minutes, and stats once while the window showed a page
 * without them. Each is marked as a background call.
 */
import type { Call } from "../../../src/lib/diagnostics";
import { recordCall } from "../more";
import { hex, NOW } from "../util";

const SECOND = 1_000;

function background(secondsAgo: number, operation: string, detail: string, durationMs: number): Omit<Call, "id"> {
  const seed = `background:${operation}:${secondsAgo}`;
  return {
    at: NOW - secondsAgo * SECOND,
    kind: "command",
    operation,
    detail,
    durationMs,
    outcome: "ok",
    status: "0",
    error: null,
    traceId: hex(`${seed}:trace`, 32),
    spanId: hex(`${seed}:span`, 16),
    background: true,
  };
}

for (const call of [
  background(350, "wslc image list", "wslc.exe image list --format json", 74),
  background(320, "wslc volume list", "wslc.exe volume list --format json", 51),
  background(155, "wslc stats", "wslc.exe stats --no-trunc --format json", 1_912),
  background(50, "wslc image list", "wslc.exe image list --format json", 69),
  background(20, "wslc volume list", "wslc.exe volume list --format json", 48),
]) {
  recordCall(call);
}
