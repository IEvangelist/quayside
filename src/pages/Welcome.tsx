import { RefreshCw, TriangleExclamationPoint } from "lucide-react";
import { useState } from "react";
import { EngineAction, engineSentence } from "../components/EngineSwitcher";
import { AddRemoteButton, WelcomeRemotes } from "../components/RemoteEngines";
import { elsewhereLamp, engineLamp, Lamp } from "../components/status";
import { Banner, Button } from "../components/ui";
import { enginesElsewhere, useEngine } from "../lib/engine";
import { EngineGlyph } from "../components/art";
import { platform } from "../lib/platform";
import { engineNames, type EngineKind } from "../lib/api";
import { useT, type Translate } from "../lib/i18n";

const about: Record<string, string> = {
  wslc: "Microsoft's container runtime, included with WSL. Runs Linux containers without a separate engine to install.",
  docker: {
    windows: "The open-source Docker Engine. Quayside uses the docker CLI on Windows or inside a running WSL distro.",
    macos: "The open-source Docker Engine. Quayside uses the docker CLI and its context, such as Colima or OrbStack.",
    linux: "The open-source Docker Engine. Quayside uses the docker CLI, with dockerd rootful or rootless.",
  }[platform],
  podman:
    platform === "linux"
      ? "The open-source, daemonless engine. Runs containers right on this computer, rootless."
      : "The open-source, daemonless engine. Runs Linux containers inside a Podman machine.",
  apple: "Apple's open-source container runtime. Runs each Linux container in its own lightweight VM on Apple silicon.",
};

/** "WSL Containers, Docker Engine or Podman": the engines this computer can run, as the backend lists them. */
export function engineList(kinds: EngineKind[]) {
  const names = kinds.map((k) => (k === "apple" ? "Apple's containers" : engineNames[k]));
  return names.length === 1 ? names[0] : `${names.slice(0, -1).join(", ")} or ${names[names.length - 1]}`;
}

/** What the engines run, in a sentence: Linux containers on each Linux engine, and Windows containers on Windows Containers. */
export function engineLede(kinds: EngineKind[], t: Translate) {
  const linux = kinds.filter((k) => k !== "windows");
  if (!kinds.includes("windows")) return t("welcome.lede.linux", "Quayside runs Linux containers on {{engines}}.", { engines: engineList(linux) });
  if (!linux.length) return t("welcome.lede.windows", "Quayside runs Windows containers on Windows Containers.");
  return t("welcome.lede.both", "Quayside runs Linux containers on {{engines}}, and Windows containers on Windows Containers.", { engines: engineList(linux) });
}

export function WelcomePage() {
  const { engines, phase, bootError, retryBoot, refresh } = useEngine();
  const [checking, setChecking] = useState(false);
  const anyReady = engines.some((e) => e.state.kind === "ready");
  const t = useT();
  const aboutOf = (kind: EngineKind) =>
    kind === "windows"
      ? t(
          "welcome.about.windows",
          "Docker's Windows engine, as a Windows service Quayside sets up. Runs Windows containers, such as Server Core and Nano Server images, beside your Linux engine.",
        )
      : about[kind];

  return (
    <main className="welcome" id="main" tabIndex={-1}>
      <div className="welcome-inner">
        <div style={{ display: "grid", gap: "var(--s3)" }}>
          <h1>{phase === "loading" ? "Looking for container engines…" : anyReady ? "Choose a container engine" : "Set up a container engine"}</h1>
          <p className="welcome-lede">
            {engineLede(engines.length ? engines.map((e) => e.kind) : platform === "windows" ? ["wslc", "docker", "podman"] : ["docker", "podman"], t)} You can switch any time; each engine keeps its own containers, images and volumes.
          </p>
        </div>

        {phase === "error" && bootError && (
          <Banner tone="danger" icon={TriangleExclamationPoint} title="Quayside couldn't check for engines" actions={<Button size="sm" onPress={retryBoot}>Try Again</Button>}>
            {bootError.message}
          </Banner>
        )}

        <div className="engine-cards" aria-busy={phase === "loading"}>
          {phase === "loading"
            ? [0, 1].map((i) => (
                <div key={i} className="engine-card" aria-hidden="true">
                  <span className="skeleton" style={{ width: "40%", height: "1rem" }} />
                  <span className="skeleton" style={{ width: "90%" }} />
                  <span className="skeleton" style={{ width: "70%" }} />
                </div>
              ))
            : engines.map((info) => (
                <section key={info.kind} className="engine-card" aria-labelledby={`engine-${info.kind}`}>
                  <div style={{ display: "flex", alignItems: "center", gap: "var(--s3)" }}>
                    <EngineGlyph kind={info.kind} size={32} />
                    <h2 id={`engine-${info.kind}`} style={{ marginRight: "auto" }}>
                      {info.displayName}
                    </h2>
                    <Lamp spec={engineLamp(info.state)} />
                  </div>
                  <p className="engine-card-body">{aboutOf(info.kind)}</p>
                  <p className="subtle" style={{ fontSize: "var(--text-sm)" }}>
                    {engineSentence(info)}
                  </p>
                  <div className="engine-card-foot">
                    <EngineAction info={info} isCurrent={false} />
                  </div>
                </section>
              ))}
          {phase === "ready" &&
            enginesElsewhere(engines).map((e) => (
              <section key={e.kind} className="engine-card" data-elsewhere="" aria-disabled="true" aria-labelledby={`engine-${e.kind}`}>
                <div style={{ display: "flex", alignItems: "center", gap: "var(--s3)" }}>
                  <EngineGlyph kind={e.kind} size={32} />
                  <h2 id={`engine-${e.kind}`} style={{ marginRight: "auto" }}>
                    {e.displayName}
                  </h2>
                  <Lamp spec={elsewhereLamp} />
                </div>
                <p className="engine-card-body">{aboutOf(e.kind)}</p>
                <p className="subtle" style={{ fontSize: "var(--text-sm)" }}>
                  {e.reason}
                </p>
              </section>
            ))}
        </div>

        {phase === "ready" && <WelcomeRemotes />}

        {phase === "ready" && (
          <div className="welcome-actions">
            <Button
              variant="quiet"
              icon={RefreshCw}
              isPending={checking}
              onPress={async () => {
                setChecking(true);
                try {
                  await refresh();
                } finally {
                  setChecking(false);
                }
              }}
            >
              Check Again
            </Button>
            <AddRemoteButton size="md" />
          </div>
        )}
      </div>
    </main>
  );
}
