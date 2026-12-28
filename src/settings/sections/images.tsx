import { CircleArrowUp, CloudDownload, Trash } from "lucide-react";
import { Button } from "../../components/ui";
import { formatRelative, pluralize } from "../../lib/format";
import { useCosign, useImageUpdates, useUpdateCheck } from "../../lib/imageUpdates";
import { usePreferences } from "../../lib/preferences";
import { Choice } from "../controls";
import type { SettingsSection } from "../types";

export const id = "images";
export const order = 25;

/** Check Images, with where the last check left things under the label. */
function CheckNow() {
  const { check, progress, checking } = useUpdateCheck();
  return (
    <Button icon={CircleArrowUp} isPending={checking} onPress={() => void check(null, true)}>
      {progress?.total ? `Checking ${progress.done} of ${progress.total}…` : checking ? "Checking…" : "Check Images"}
    </Button>
  );
}

function LastChecked() {
  const updates = useImageUpdates();
  const checks = updates.data?.checks ?? [];
  const available = checks.filter((c) => c.status === "updateAvailable").length;
  const at = updates.data?.checkedMs;
  const line = !at
    ? "Images on this engine haven't been checked yet."
    : `Last checked ${formatRelative(at / 1000)}. ${available ? `${pluralize(available, "tag")} can be updated.` : "Every image is up to date."}`;
  return (
    <span className="setting-hint" data-tone={available ? "info" : undefined} aria-live="polite">
      {line}
    </span>
  );
}

function CosignControl() {
  const cosign = useCosign();
  if (cosign.isPending) return null;
  if (cosign.data?.managed) {
    return (
      <Button icon={Trash} onPress={() => void cosign.remove()}>
        Remove
      </Button>
    );
  }
  if (cosign.data?.path) return null;
  return (
    <Button icon={CloudDownload} isPending={cosign.installing} isDisabled={!cosign.data?.pinned} onPress={() => void cosign.install()}>
      Get cosign
    </Button>
  );
}

function CosignStatusLine() {
  const cosign = useCosign();
  const line = cosign.isPending
    ? ""
    : cosign.data?.managed
      ? `Quayside's own copy, ${cosign.data.pinned ?? "pinned"}, in its tools folder.`
      : cosign.data?.path
        ? `Using ${cosign.data.path}.`
        : cosign.data?.pinned
          ? `Not here yet. Get cosign downloads ${cosign.data.pinned} from its GitHub release and checks it against the published checksum.`
          : "No cosign release is published for this computer. Put cosign on your PATH to check signatures.";
  return <span className="setting-hint upd-cosign-line">{line}</span>;
}

export function useSection(): SettingsSection {
  const { preferences, update } = usePreferences();
  return {
    id,
    title: "Images",
    resetKeys: ["imageUpdateChecks"],
    rows: [
      {
        id: "image-update-checks",
        keys: ["imageUpdateChecks"],
        label: "Check for image updates",
        hint: "Quayside asks each image's registry whether its tag points at a newer image, while the window is idle. Nothing is downloaded. Off makes no requests; you can still check from the Images page.",
        keywords: "image update updates check automatic daily weekly registry digest outdated newer tag schedule background",
        render: () => (
          <Choice
            label="Check for image updates"
            value={preferences.imageUpdateChecks}
            onChange={(imageUpdateChecks) => update({ imageUpdateChecks })}
            options={[
              { id: "off", label: "Off" },
              { id: "daily", label: "Daily" },
              { id: "weekly", label: "Weekly" },
            ]}
          />
        ),
      },
      {
        id: "image-update-check-now",
        label: "Last check",
        keywords: "image update check now registry last checked",
        render: () => <CheckNow />,
        preview: () => <LastChecked />,
      },
      {
        id: "image-signatures",
        label: "Signature checks",
        hint: "The Updates tab checks who signed an image with cosign, the Sigstore project's tool. Keyless checks contact Sigstore's public services.",
        keywords: "cosign sigstore signature signed verify trust provenance slsa attestation rekor fulcio",
        render: () => <CosignControl />,
        preview: () => <CosignStatusLine />,
      },
    ],
  };
}
