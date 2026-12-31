import { useT, type Translate } from "../../lib/i18n";
import { switchRow } from "../controls";
import type { SettingsSection, SettingsGroupId } from "../types";

export const id = "builds";
export const order = 27;
export const group: SettingsGroupId = "images";
export const heading = (t: Translate) => t("settings.builds.title", "Builds");

export function useSection(): SettingsSection {
  const t = useT();
  return {
    id,
    title: heading(t),
    resetKeys: ["imageSuggestions"],
    rows: [
      {
        ...switchRow(
          "imageSuggestions",
          t("settings.builds.imageSuggestions.label", "Suggest images from registries while you type"),
          t(
            "settings.builds.imageSuggestions.hint",
            "The Dockerfile editor asks registries for images, tags and digests that match the name you're typing: Docker Hub, Quay, Microsoft Artifact Registry, GitHub and the registries you signed in to. Each registry gets only the name, and only when the name is on it. Off, the editor suggests the engine's images, Quayside's own list of official images and the file's stages.",
          ),
        ),
        keywords: t(
          "settings.builds.imageSuggestions.keywords",
          "dockerfile editor completion autocomplete suggestions intellisense image tag digest registry docker hub quay mcr ghcr privacy network",
        ),
        wide: true,
      },
    ],
  };
}
