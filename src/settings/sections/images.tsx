import { CircleArrowUp, CloudDownload, Trash } from "lucide-react";
import { Button } from "../../components/ui";
import { formatRelative } from "../../lib/format";
import { useT, type Translate } from "../../lib/i18n";
import { useCosign, useImageUpdates, useUpdateCheck } from "../../lib/imageUpdates";
import { usePreferences } from "../../lib/preferences";
import { Choice } from "../controls";
import type { SettingsSection, SettingsGroupId } from "../types";

export const id = "images";
export const order = 25;
export const group: SettingsGroupId = "images";
export const heading = (t: Translate) => t("settings.images.title", "Images");

/** Check Images, with where the last check left things under the label. */
function CheckNow() {
  const t = useT();
  const { check, progress, checking } = useUpdateCheck();
  return (
    <Button icon={CircleArrowUp} isPending={checking} onPress={() => void check(null, true)}>
      {progress?.total
        ? t("settings.images.checkNow.progress", "Checking {{done}} of {{total}}…", { done: progress.done, total: progress.total })
        : checking
          ? t("settings.images.checkNow.checking", "Checking…")
          : t("settings.images.checkNow.button", "Check Images")}
    </Button>
  );
}

function LastChecked() {
  const t = useT();
  const updates = useImageUpdates();
  const checks = updates.data?.checks ?? [];
  const available = checks.filter((c) => c.status === "updateAvailable").length;
  const at = updates.data?.checkedMs;
  const line = !at
    ? t("settings.images.checkNow.never", "Images on this engine haven't been checked yet.")
    : available
      ? t(
          "settings.images.checkNow.updatable",
          { one: "Last checked {{when}}. {{count}} tag can be updated.", other: "Last checked {{when}}. {{count}} tags can be updated." },
          { count: available, when: formatRelative(at / 1000) },
        )
      : t("settings.images.checkNow.upToDate", "Last checked {{when}}. Every image is up to date.", { when: formatRelative(at / 1000) });
  return (
    <span className="setting-hint" data-tone={available ? "info" : undefined} aria-live="polite">
      {line}
    </span>
  );
}

function CosignControl() {
  const t = useT();
  const cosign = useCosign();
  if (cosign.isPending) return null;
  if (cosign.data?.managed) {
    return (
      <Button icon={Trash} onPress={() => void cosign.remove()}>
        {t("settings.images.signatures.remove", "Remove")}
      </Button>
    );
  }
  if (cosign.data?.path) return null;
  return (
    <Button icon={CloudDownload} isPending={cosign.installing} isDisabled={!cosign.data?.pinned} onPress={() => void cosign.install()}>
      {t("settings.images.signatures.get", "Get cosign")}
    </Button>
  );
}

function CosignStatusLine() {
  const t = useT();
  const cosign = useCosign();
  const line = cosign.isPending
    ? ""
    : cosign.data?.managed
      ? cosign.data.pinned != null
        ? t("settings.images.signatures.managed", "Quayside's own copy, {{version}}, in its tools folder.", { version: cosign.data.pinned })
        : t("settings.images.signatures.managedNoVersion", "Quayside's own copy, pinned, in its tools folder.")
      : cosign.data?.path
        ? t("settings.images.signatures.using", "Using {{path}}.", { path: cosign.data.path })
        : cosign.data?.pinned
          ? t(
              "settings.images.signatures.missing",
              "Not here yet. Get cosign downloads {{version}} from its GitHub release and checks it against the published checksum.",
              { version: cosign.data.pinned },
            )
          : t("settings.images.signatures.unavailable", "No cosign release is published for this computer. Put cosign on your PATH to check signatures.");
  return <span className="setting-hint upd-cosign-line">{line}</span>;
}

export function useSection(): SettingsSection {
  const t = useT();
  const { preferences, update } = usePreferences();
  const updateChecks = t("settings.images.updateChecks.label", "Check for image updates");
  return {
    id,
    title: heading(t),
    resetKeys: ["imageUpdateChecks"],
    rows: [
      {
        id: "image-update-checks",
        keys: ["imageUpdateChecks"],
        label: updateChecks,
        hint: t(
          "settings.images.updateChecks.hint",
          "Quayside asks each image's registry whether its tag points at a newer image, while the window is idle. Nothing is downloaded. Off makes no requests; you can still check from the Images page.",
        ),
        keywords: t("settings.images.updateChecks.keywords", "image update updates check automatic daily weekly registry digest outdated newer tag schedule background"),
        render: () => (
          <Choice
            label={updateChecks}
            value={preferences.imageUpdateChecks}
            onChange={(imageUpdateChecks) => update({ imageUpdateChecks })}
            options={[
              { id: "off", label: t("settings.images.updateChecks.off", "Off") },
              { id: "daily", label: t("settings.images.updateChecks.daily", "Daily") },
              { id: "weekly", label: t("settings.images.updateChecks.weekly", "Weekly") },
            ]}
          />
        ),
      },
      {
        id: "image-update-check-now",
        label: t("settings.images.checkNow.label", "Last check"),
        keywords: t("settings.images.checkNow.keywords", "image update check now registry last checked"),
        render: () => <CheckNow />,
        preview: () => <LastChecked />,
      },
      {
        id: "image-signatures",
        label: t("settings.images.signatures.label", "Signature checks"),
        hint: t("settings.images.signatures.hint", "The Updates tab checks who signed an image with cosign, the Sigstore project's tool. Keyless checks contact Sigstore's public services."),
        keywords: t("settings.images.signatures.keywords", "cosign sigstore signature signed verify trust provenance slsa attestation rekor fulcio"),
        render: () => <CosignControl />,
        preview: () => <CosignStatusLine />,
      },
    ],
  };
}
