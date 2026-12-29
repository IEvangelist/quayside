import { LoaderCircle, Moon, CircleExclamationPoint } from "lucide-react";
import { useState } from "react";
import { useActivity } from "../lib/activity";
import { engineNames, type EngineErrorPayload } from "../lib/api";
import { useEngine } from "../lib/engine";
import { useT } from "../lib/i18n";
import { restText, timeText, useResourceSaver, wakeNow, wakingTitle } from "../lib/resourceSaver";
import { Button } from "./ui";

/** An engine's message as a sentence, so what follows it reads apart. */
const sentence = (text: string) => (/[.!?]$/.test(text.trim()) ? text.trim() : `${text.trim()}.`);

/**
 * A slim bar over the page while Resource saver rests the engine: what happened, that lists show
 * what it had then, and what wakes it. While it wakes, who asked; when waking fails, why.
 */
export function RestingBanner() {
  const t = useT();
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
      notify({ tone: "danger", title: t("restingBanner.failed.title", "{{name}} didn't wake", { name }), description: (e as EngineErrorPayload).detail ?? (e as EngineErrorPayload).message }, "failure");
    } finally {
      setTrying(false);
    }
  };

  if (state.phase === "stopping" || state.phase === "waking") {
    return (
      <div className="connection-bar saver-bar" data-tone="info" role="status">
        <LoaderCircle className="connection-bar-icon pull-spinner" size={16} aria-hidden="true" />
        <span className="connection-bar-text">
          <strong>{state.phase === "waking" ? `${wakingTitle(state.engine, state.waker)}…` : t("restingBanner.stopping.title", "{{name}} is going to rest…", { name })}</strong>
          <span>{state.phase === "waking" ? t("restingBanner.waking.body", "Lists come back once it answers.") : t("restingBanner.stopping.body", "Nothing has used it for a while, so Quayside is stopping it.")}</span>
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
        <strong>{failed ? t("restingBanner.failed.title", "{{name}} didn't wake", { name }) : t("restingBanner.resting.title", "{{name}} is resting", { name })}</strong>
        <span>
          {failed
            ? t("restingBanner.failed.body", "{{error}} Lists show what it had at {{time}}.", { error: sentence(state.error ?? ""), time: timeText(restedAt) })
            : t("restingBanner.resting.body", "{{rest}} Lists show what it had then. It wakes when you start something here or a Docker client calls it.", { rest: restText(saver?.lastRest ?? null) })}
        </span>
      </span>
      <span className="connection-bar-actions">
        <Button size="sm" variant="primary" isPending={trying} onPress={() => void wake()}>
          {failed ? t("restingBanner.tryAgain", "Try Again") : t("restingBanner.wakeNow", "Wake Now")}
        </Button>
      </span>
    </div>
  );
}
