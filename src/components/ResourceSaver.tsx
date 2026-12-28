import { LoaderCircle, Moon, CircleExclamationPoint } from "lucide-react";
import { useState } from "react";
import { useActivity } from "../lib/activity";
import { engineNames, type EngineErrorPayload } from "../lib/api";
import { useEngine } from "../lib/engine";
import { restText, timeText, useResourceSaver, wakeNow, wakingTitle } from "../lib/resourceSaver";
import { Button } from "./ui";

/** An engine's message as a sentence, so what follows it reads apart. */
const sentence = (text: string) => (/[.!?]$/.test(text.trim()) ? text.trim() : `${text.trim()}.`);

/**
 * A slim bar over the page while Resource saver rests the engine: what happened, that lists show
 * what it had then, and what wakes it. While it wakes, who asked; when waking fails, why.
 */
export function RestingBanner() {
  const { active } = useEngine();
  const saver = useResourceSaver().data;
  const { notify } = useActivity();
  const [trying, setTrying] = useState(false);
  const state = saver?.on && saver.active && saver.active.engine === active?.kind ? saver.active : null;
  if (!state || state.phase === "awake") return null;
  const name = engineNames[state.engine];

  const wake = async () => {
    setTrying(true);
    try {
      await wakeNow(state.engine);
    } catch (e) {
      notify({ tone: "danger", title: `${name} didn't wake`, description: (e as EngineErrorPayload).detail ?? (e as EngineErrorPayload).message }, "failure");
    } finally {
      setTrying(false);
    }
  };

  if (state.phase === "stopping" || state.phase === "waking") {
    return (
      <div className="connection-bar saver-bar" data-tone="info" role="status">
        <LoaderCircle className="connection-bar-icon pull-spinner" size={16} aria-hidden="true" />
        <span className="connection-bar-text">
          <strong>{state.phase === "waking" ? `${wakingTitle(state.engine, state.waker)}…` : `${name} is going to rest…`}</strong>
          <span>{state.phase === "waking" ? "Lists come back once it answers." : "Nothing has used it for a while, so Quayside is stopping it."}</span>
        </span>
      </div>
    );
  }

  const failed = !!state.error;
  // Lists show what the engine had when it rested, not when a wake failed.
  const restedAt = saver?.lastRest?.atMs ?? state.sinceMs;
  return (
    <div className="connection-bar saver-bar" data-tone={failed ? "warn" : "info"} role="status">
      {failed ? <CircleExclamationPoint className="connection-bar-icon" size={16} aria-hidden="true" /> : <Moon className="connection-bar-icon" size={16} aria-hidden="true" />}
      <span className="connection-bar-text">
        <strong>{failed ? `${name} didn't wake` : `${name} is resting`}</strong>
        <span>
          {failed
            ? `${sentence(state.error ?? "")} Lists show what it had at ${timeText(restedAt)}.`
            : `${restText(saver?.lastRest ?? null)} Lists show what it had then. It wakes when you start something here or a Docker client calls it.`}
        </span>
      </span>
      <span className="connection-bar-actions">
        <Button size="sm" variant="primary" isPending={trying} onPress={() => void wake()}>
          {failed ? "Try Again" : "Wake Now"}
        </Button>
      </span>
    </div>
  );
}
