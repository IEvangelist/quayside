import { KeyRound, Telescope } from "lucide-react";
import { useNavigate } from "react-router";
import { EngineRows } from "../../components/EngineNetwork";
import { describeSignIn, SignInAgainButton, signInExpires, SignOutButton, useRegistries } from "../../components/Registries";
import { RegistryMirrors } from "../../components/RegistryMirrors";
import { Button } from "../../components/ui";
import { useEngine } from "../../lib/engine";
import { mirrorsTopic } from "../../lib/mirrors";
import { exploreHref } from "../../lib/registry";
import { useUi } from "../../lib/ui";
import type { SettingRow, SettingsSection } from "../types";

export const id = "registries";
export const order = 20;

const MIRROR_WORDS = "mirror mirrors registry-mirrors pull-through cache artifactory harbor nexus mirror.gcr.io docker hub rate limit toomanyrequests slow pulls";

export function useSection(): SettingsSection {
  const registries = useRegistries();
  const { active, engines } = useEngine();
  const { openSignIn } = useUi();
  const navigate = useNavigate();
  return {
    id,
    title: "Registries",
    rows: [
      ...(registries.data ?? []).map<SettingRow>((r) => {
        const expires = signInExpires(r);
        const how = describeSignIn(r);
        return {
          id: `registry-${r.server}`,
          label: r.server,
          hint: `Signed in${how ? ` ${how}` : ""}.${expires ? " The token expires after a few hours; sign in again when pulls or pushes start failing." : ""}`,
          keywords: "registry sign in login logout docker hub ghcr acr ecr gcr artifact credentials cli",
          render: () => (
            <div style={{ display: "flex", gap: "var(--s2)" }}>
              <Button size="sm" variant="quiet" icon={Telescope} onPress={() => navigate(exploreHref(r.server))}>
                Browse
              </Button>
              {expires && <SignInAgainButton server={r.server} />}
              <SignOutButton server={r.server} />
            </div>
          ),
        };
      }),
      {
        id: "registry-add",
        label: registries.data?.length ? "Another registry" : "Sign in to a registry",
        hint: active
          ? "Private images, pushes and private tabs in Explore need you to be signed in. GitHub, Azure, AWS and Google registries sign in with their own CLI, so there's nothing to type. The engine keeps your token; Quayside only remembers which registries you used."
          : "Choose an engine first. Each engine keeps its own sign-ins.",
        keywords: "registry sign in login docker hub ghcr acr ecr gcr artifact credentials token cli oauth",
        render: () => (
          <Button size="sm" variant="primary" icon={KeyRound} isDisabled={!active} onPress={() => openSignIn()}>
            Sign In…
          </Button>
        ),
      },
      {
        id: "registry-mirrors",
        label: "Mirrors",
        hint: "Images come from the first mirror that has them, then from the registry itself. Quayside's own registry reads, such as Explore's, use them at once; engines get them when you apply them below.",
        keywords: MIRROR_WORDS,
        wide: true,
        render: () => <RegistryMirrors />,
      },
      {
        id: "registry-mirror-engines",
        label: "Mirrors in engines",
        hint: "Engines pull through mirrors from their own settings. Apply writes Quayside's mirrors where Quayside runs the engine, without stopping containers; the others say where to add them.",
        keywords: `${MIRROR_WORDS} engine engines docker podman wsl daemon.json registries.conf apply reload`,
        wide: true,
        render: () => <EngineRows engines={engines} topic={mirrorsTopic} />,
      },
    ],
  };
}
