import { getVersion } from "@tauri-apps/api/app";
import { useIsFetching, useQueryClient } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import { useEngine } from "../lib/engine";
import { useT } from "../lib/i18n";
import { readString, writeString } from "../lib/storage";
import { BrandMark } from "./art";

let versionPromise: Promise<string> | null = null;
/** The app's version, read once. */
export function useAppVersion() {
  const [version, setVersion] = useState<string | null>(null);
  useEffect(() => {
    versionPromise ??= getVersion().catch(() => "");
    void versionPromise.then(setVersion);
  }, []);
  return version;
}

const LAST_ENGINE = "quayside.lastEngineName";
const SLOWEST_MS = 6000;

/**
 * Covers the window while Quayside finds engines and loads the first page's data, then fades out to
 * a filled-in workspace. It says what it's actually waiting on, and never waits past a few seconds.
 */
export function Splash() {
  const t = useT();
  const { phase, active, engines } = useEngine();
  const version = useAppVersion();
  const queryClient = useQueryClient();
  const kind = active?.kind;
  const name = engines.find((e) => e.kind === kind)?.displayName ?? readString(LAST_ENGINE);
  const fetchingContainers = useIsFetching({ queryKey: [kind, "containers"] });
  const [stage, setStage] = useState<"engines" | "data" | "done">("engines");
  const [gone, setGone] = useState(false);

  useEffect(() => {
    if (phase === "error" || (phase === "ready" && !active)) setStage("done");
    else if (phase === "ready") setStage((s) => (s === "engines" ? "data" : s));
  }, [phase, active]);

  useEffect(() => {
    if (kind && name) writeString(LAST_ENGINE, name);
  }, [kind, name]);

  useEffect(() => {
    if (stage !== "data" || !kind) return;
    const settled = queryClient.getQueryState([kind, "containers"]);
    if (settled && settled.status !== "pending" && fetchingContainers === 0) setStage("done");
  }, [stage, kind, fetchingContainers, queryClient]);

  useEffect(() => {
    const id = window.setTimeout(() => setStage("done"), SLOWEST_MS);
    return () => window.clearTimeout(id);
  }, []);

  useEffect(() => {
    if (stage !== "done") return;
    const id = window.setTimeout(() => setGone(true), 260);
    return () => window.clearTimeout(id);
  }, [stage]);

  if (gone) return null;
  const message = stage === "engines" ? t("splash.finding", "Finding your container engines…") : name == null ? t("splash.connectingAny", "Connecting to your engine…") : t("splash.connecting", "Connecting to {{name}}…", { name });

  return (
    <div className="splash" data-leaving={stage === "done" || undefined} role="status" aria-live="polite">
      <div className="splash-card">
        <BrandMark size={72} />
        <div className="splash-name">
          {/* i18n-ignore: the product's name */}
          <span className="splash-word">Quayside</span>
          {version && <span className="splash-version num">{t("splash.version", "Version {{version}}", { version })}</span>}
        </div>
        <div className="splash-progress" aria-hidden="true">
          <span />
        </div>
        <span className="splash-message">{stage === "done" ? t("splash.ready", "Ready") : message}</span>
      </div>
    </div>
  );
}
