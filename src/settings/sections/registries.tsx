import { KeyRound, Telescope } from "lucide-react";
import { useNavigate } from "react-router";
import { EngineRows } from "../../components/EngineNetwork";
import { describeSignIn, SignInAgainButton, signInExpires, SignOutButton, useRegistries } from "../../components/Registries";
import { RegistryMirrors } from "../../components/RegistryMirrors";
import { Button } from "../../components/ui";
import { useEngine } from "../../lib/engine";
import { useT } from "../../lib/i18n";
import { mirrorsTopic } from "../../lib/mirrors";
import { exploreHref } from "../../lib/registry";
import { useUi } from "../../lib/ui";
import type { SettingRow, SettingsSection } from "../types";

export const id = "registries";
export const order = 20;

export function useSection(): SettingsSection {
  const t = useT();
  const registries = useRegistries();
  const { active, engines } = useEngine();
  const { openSignIn } = useUi();
  const navigate = useNavigate();
  const mirrorWords = t(
    "settings.registries.registryMirrors.keywords",
    "mirror mirrors registry-mirrors pull-through cache artifactory harbor nexus mirror.gcr.io docker hub rate limit toomanyrequests slow pulls",
  );
  return {
    id,
    title: t("settings.registries.title", "Registries"),
    rows: [
      ...(registries.data ?? []).map<SettingRow>((r) => {
        const expires = signInExpires(r);
        const how = describeSignIn(r);
        return {
          id: `registry-${r.server}`,
          label: r.server,
          hint: how
            ? expires
              ? t("settings.registries.registry.signedInHowExpires", "Signed in {{how}}. The token expires after a few hours; sign in again when pulls or pushes start failing.", { how })
              : t("settings.registries.registry.signedInHow", "Signed in {{how}}.", { how })
            : expires
              ? t("settings.registries.registry.signedInExpires", "Signed in. The token expires after a few hours; sign in again when pulls or pushes start failing.")
              : t("settings.registries.registry.signedIn", "Signed in."),
          keywords: t("settings.registries.registry.keywords", "registry sign in login logout docker hub ghcr acr ecr gcr artifact credentials cli"),
          render: () => (
            <div style={{ display: "flex", gap: "var(--s2)" }}>
              <Button size="sm" variant="quiet" icon={Telescope} onPress={() => navigate(exploreHref(r.server))}>
                {t("settings.registries.registry.browse", "Browse")}
              </Button>
              {expires && <SignInAgainButton server={r.server} />}
              <SignOutButton server={r.server} />
            </div>
          ),
        };
      }),
      {
        id: "registry-add",
        label: registries.data?.length ? t("settings.registries.registryAdd.anotherLabel", "Another registry") : t("settings.registries.registryAdd.label", "Sign in to a registry"),
        hint: active
          ? t(
              "settings.registries.registryAdd.hint",
              "Private images, pushes and private tabs in Explore need you to be signed in. GitHub, Azure, AWS and Google registries sign in with their own CLI, so there's nothing to type. The engine keeps your token; Quayside only remembers which registries you used.",
            )
          : t("settings.registries.registryAdd.noEngine", "Choose an engine first. Each engine keeps its own sign-ins."),
        keywords: t("settings.registries.registryAdd.keywords", "registry sign in login docker hub ghcr acr ecr gcr artifact credentials token cli oauth"),
        render: () => (
          <Button size="sm" variant="primary" icon={KeyRound} isDisabled={!active} onPress={() => openSignIn()}>
            {t("settings.registries.registryAdd.signIn", "Sign In…")}
          </Button>
        ),
      },
      {
        id: "registry-mirrors",
        label: t("settings.registries.registryMirrors.label", "Mirrors"),
        hint: t(
          "settings.registries.registryMirrors.hint",
          "Images come from the first mirror that has them, then from the registry itself. Quayside's own registry reads, such as Explore's, use them at once; engines get them when you apply them below.",
        ),
        keywords: mirrorWords,
        wide: true,
        render: () => <RegistryMirrors />,
      },
      {
        id: "registry-mirror-engines",
        label: t("settings.registries.registryMirrorEngines.label", "Mirrors in engines"),
        hint: t(
          "settings.registries.registryMirrorEngines.hint",
          "Engines pull through mirrors from their own settings. Apply writes Quayside's mirrors where Quayside runs the engine, without stopping containers; the others say where to add them.",
        ),
        keywords: `${mirrorWords} ${t("settings.registries.registryMirrorEngines.keywords", "engine engines docker podman wsl daemon.json registries.conf apply reload")}`,
        wide: true,
        render: () => <EngineRows engines={engines} topic={mirrorsTopic} />,
      },
    ],
  };
}
