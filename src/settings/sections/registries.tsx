import { KeyRound, Telescope } from "lucide-react";
import { useNavigate } from "react-router";
import { describeSignIn, SignInAgainButton, signInExpires, SignOutButton, useRegistries } from "../../components/Registries";
import { Button } from "../../components/ui";
import { useEngine } from "../../lib/engine";
import { exploreHref } from "../../lib/registry";
import { useUi } from "../../lib/ui";
import type { SettingRow, SettingsSection } from "../types";

export const id = "registries";
export const order = 20;

export function useSection(): SettingsSection {
  const registries = useRegistries();
  const { active } = useEngine();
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
    ],
  };
}
