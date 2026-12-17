import { RefreshCw, TriangleExclamationPoint } from "lucide-react";
import { useState } from "react";
import { BrandMark } from "../components/art";
import { EngineAction, engineSentence } from "../components/EngineSwitcher";
import { engineLamp, Lamp } from "../components/status";
import { Banner, Button } from "../components/ui";
import { useEngine } from "../lib/engine";

const about: Record<string, string> = {
  wslc: "Microsoft's container runtime, included with WSL. Runs Linux containers without a separate engine to install.",
  docker: "The open-source Docker Engine, without Docker Desktop. Berth uses the docker CLI on Windows or inside a running WSL distro.",
  podman: "The open-source, daemonless engine. Runs Linux containers inside a Podman machine.",
};

export function WelcomePage() {
  const { engines, phase, bootError, retryBoot, refresh } = useEngine();
  const [checking, setChecking] = useState(false);
  const anyReady = engines.some((e) => e.state.kind === "ready");

  return (
    <main className="welcome" id="main" tabIndex={-1}>
      <div className="welcome-inner">
        <div style={{ display: "flex", alignItems: "center", gap: "var(--s2)" }}>
          <BrandMark size={24} />
          <span className="brand-name" style={{ fontWeight: 650 }}>
            Berth
          </span>
        </div>
        <div style={{ display: "grid", gap: "var(--s3)" }}>
          <h1>{phase === "loading" ? "Looking for container engines…" : anyReady ? "Choose a container engine" : "Set up a container engine"}</h1>
          <p className="welcome-lede">
            Berth runs Linux containers on WSL Containers, Docker Engine or Podman. You can switch any time; each engine keeps its own containers, images and volumes.
          </p>
        </div>

        {phase === "error" && bootError && (
          <Banner tone="danger" icon={TriangleExclamationPoint} title="Berth couldn't check for engines" actions={<Button size="sm" onPress={retryBoot}>Try Again</Button>}>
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
                  <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: "var(--s3)" }}>
                    <h2 id={`engine-${info.kind}`}>{info.displayName}</h2>
                    <Lamp spec={engineLamp(info.state)} />
                  </div>
                  <p className="engine-card-body">{about[info.kind]}</p>
                  <p className="subtle" style={{ fontSize: "var(--text-sm)" }}>
                    {engineSentence(info)}
                  </p>
                  <div className="engine-card-foot">
                    <EngineAction info={info} isCurrent={false} />
                  </div>
                </section>
              ))}
        </div>

        {phase === "ready" && (
          <div>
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
          </div>
        )}
      </div>
    </main>
  );
}
