import { RefreshCw, TriangleExclamationPoint } from "lucide-react";
import { useState } from "react";
import { EngineAction } from "../components/EngineAction";
import { engineSentence } from "../components/EngineSwitcher";
import { AddRemoteButton, RemoteCard, useRemoteCheck, useUseRemote } from "../components/RemoteEngines";
import { elsewhereLamp, engineLamp, Lamp } from "../components/status";
import { Banner, Button } from "../components/ui";
import { enginesElsewhere, useEngine } from "../lib/engine";
import { EngineGlyph } from "../components/art";
import { platform } from "../lib/platform";
import { engineNames, type EngineKind } from "../lib/api";
import { t as translate, useT, type Translate } from "../lib/i18n";
import { formatList } from "../lib/lists";

/** What an engine is, on its card. */
function aboutEngine(kind: EngineKind, t: Translate): string {
  switch (kind) {
    case "wslc":
      return t("welcome.about.wslc", "Microsoft's container runtime, included with WSL. Runs Linux containers without a separate engine to install.");
    case "docker":
      return t(
        "welcome.about.docker",
        {
          windows: "The open-source Docker Engine. Quayside uses the docker CLI on Windows or inside a running WSL distro.",
          macos: "The open-source Docker Engine. Quayside uses the docker CLI and its context, such as Colima or OrbStack.",
          other: "The open-source Docker Engine. Quayside uses the docker CLI, with dockerd rootful or rootless.",
        },
        { select: platform },
      );
    case "podman":
      return t(
        "welcome.about.podman",
        {
          linux: "The open-source, daemonless engine. Runs containers right on this computer, rootless.",
          other: "The open-source, daemonless engine. Runs Linux containers inside a Podman machine.",
        },
        { select: platform },
      );
    case "apple":
      return t("welcome.about.apple", "Apple's open-source container runtime. Runs each Linux container in its own lightweight VM on Apple silicon.");
    case "windows":
      return t(
        "welcome.about.windows",
        "Docker's Windows engine, as a Windows service Quayside sets up. Runs Windows containers, such as Server Core and Nano Server images, beside your Linux engine.",
      );
  }
}

/** "WSL Containers, Docker Engine or Podman": the engines this computer can run, as the backend lists them. */
export function engineList(kinds: EngineKind[], t: Translate = translate) {
  return formatList(
    kinds.map((k) => (k === "apple" ? t("welcome.engines.apple", "Apple's containers") : engineNames[k])),
    "or",
  );
}

/** What the engines run, in a sentence: Linux containers on each Linux engine, and Windows containers on Windows Containers. */
export function engineLede(kinds: EngineKind[], t: Translate) {
  const linux = kinds.filter((k) => k !== "windows");
  if (!kinds.includes("windows")) return t("welcome.lede.linux", "Quayside runs Linux containers on {{engines}}.", { engines: engineList(linux, t) });
  if (!linux.length) return t("welcome.lede.windows", "Quayside runs Windows containers on Windows Containers.");
  return t("welcome.lede.both", "Quayside runs Linux containers on {{engines}}, and Windows containers on Windows Containers.", { engines: engineList(linux, t) });
}

/** The Welcome page's remote engines: with no engine here, one on another computer still works. */
export function WelcomeRemotes() {
  const t = useT();
  const { remotes } = useEngine();
  const { pending, use } = useUseRemote();
  const checking = useRemoteCheck(remotes.length > 0);
  if (!remotes.length) return null;
  return (
    <section className="welcome-remotes" aria-labelledby="welcome-remotes-title">
      <h2 id="welcome-remotes-title" className="welcome-remotes-title">
        {t("remoteEngineParts.title", "Remote engines")}
      </h2>
      <ul className="engine-cards-list" aria-busy={checking || undefined}>
        {remotes.map((view) => (
          <RemoteCard key={view.id} view={view} isCurrent={false} connected pending={pending === view.id} onUse={() => void use(view)} />
        ))}
      </ul>
    </section>
  );
}

export function WelcomePage() {
  const { engines, phase, bootError, retryBoot, refresh } = useEngine();
  const [checking, setChecking] = useState(false);
  const anyReady = engines.some((e) => e.state.kind === "ready");
  const t = useT();

  return (
    <main className="welcome" id="main" tabIndex={-1}>
      <div className="welcome-inner">
        <div style={{ display: "grid", gap: "var(--s3)" }}>
          <h1>
            {phase === "loading"
              ? t("welcome.title.looking", "Looking for container engines…")
              : anyReady
                ? t("welcome.title.choose", "Choose a container engine")
                : t("welcome.title.setUp", "Set up a container engine")}
          </h1>
          <p className="welcome-lede">
            {engineLede(engines.length ? engines.map((e) => e.kind) : platform === "windows" ? ["wslc", "docker", "podman"] : ["docker", "podman"], t)}{" "}
            {t("welcome.lede.switch", "You can switch any time; each engine keeps its own containers, images and volumes.")}
          </p>
        </div>

        {phase === "error" && bootError && (
          <Banner
            tone="danger"
            icon={TriangleExclamationPoint}
            title={t("welcome.bootError.title", "Quayside couldn't check for engines")}
            actions={
              <Button size="sm" onPress={retryBoot}>
                {t("welcome.bootError.retry", "Try Again")}
              </Button>
            }
          >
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
                  <p className="engine-card-body">{aboutEngine(info.kind, t)}</p>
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
                <p className="engine-card-body">{aboutEngine(e.kind, t)}</p>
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
              {t("welcome.checkAgain", "Check Again")}
            </Button>
            <AddRemoteButton size="md" />
          </div>
        )}
      </div>
    </main>
  );
}
