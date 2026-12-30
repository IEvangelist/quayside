/**
 * Startup that waits only for the engine in use (docs/specs/retro-0.12.md, retro-engine-calls): its
 * containers show as soon as it answers, while Quayside is still looking for the other engines.
 */
import type { EngineErrorPayload, EngineInfo } from "../../../src/lib/api";
import type { Handler } from "../plumbing";
import { scenario } from "../world";

export const scenarios = {
  "retro-engine-calls-slow-detection":
    "Docker Engine takes 15 seconds to answer at startup: WSL Containers, the engine in use, shows its containers at once, and the engine list says Quayside is still looking for the others.",
  "retro-engine-calls-detection-fails": "Looking for the other engines fails after the engine in use answered, so the window asks for the engines again.",
};

/** How long the other engines take to answer in the slow scenario. */
const LOOKING_MS = 15_000;
const slow = scenario === "retro-engine-calls-slow-detection";
const failing = scenario === "retro-engine-calls-detection-fails";

/** Every engine, as startup's answer listed them. */
let all: EngineInfo[] = [];

export const handlers: Record<string, Handler> = {
  engines_found: () => {
    if (failing) throw { code: "io", message: "Quayside couldn't finish looking for engines.", detail: null } satisfies EngineErrorPayload;
    return slow ? new Promise<EngineInfo[]>((resolve) => setTimeout(() => resolve(all), LOOKING_MS)) : all;
  },
};

type Bootstrap = { engines: EngineInfo[]; active: { kind: string } | null; detecting?: boolean };

export const wraps: Record<string, (base: Handler) => Handler> = {
  engines_bootstrap: (base) => (args) => {
    const answer = base(args) as Bootstrap;
    all = answer.engines;
    if (!(slow || failing) || !answer.active) return answer;
    return { ...answer, engines: answer.engines.filter((e) => e.kind === answer.active?.kind), detecting: true } satisfies Bootstrap;
  },
};
