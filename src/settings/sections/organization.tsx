import { FlaskConical } from "lucide-react";
import { useNavigate } from "react-router";
import { ExportTemplates, ImageCheck, OfflineBundles, RegistryRules, ReportingPanel, SignedImages } from "../../components/Organization";
import { ViewPolicy } from "../../components/PolicyDialog";
import { Button } from "../../components/ui";
import { useEngine } from "../../lib/engine";
import { useFeatures, type Feature } from "../../lib/features";
import { intervalText, useOrg, type OrgStatus } from "../../lib/org";
import type { SettingRow, SettingsSection } from "../types";

export const id = "organization";
export const order = 15;

const WORDS = "organization company enterprise it admin administrator policy managed";

function reportingRow(status: OrgStatus, feature: Feature, turnOn: () => void): SettingRow {
  const r = status.reporting;
  const keywords = `${WORDS} reporting report reports opentelemetry otlp collector metrics telemetry compliance inventory what was sent labs`;
  if (feature.active) {
    return {
      id: "org-reporting",
      label: "Organization reporting",
      hint: `Quayside sends its version, engines, flags, counts and vulnerability totals ${intervalText(r.minutes ?? 60)}. ${r.names ? "Names go too, as your organization's policy asks." : "Names stay on this computer."}`,
      keywords,
      wide: true,
      render: () => <ReportingPanel reporting={r} />,
    };
  }
  const lockedOff = feature.lock?.by === "policy" && feature.lock.rule !== "on";
  return {
    id: "org-reporting",
    label: "Organization reporting",
    tag: "Off",
    hint: lockedOff
      ? "Your organization's policy keeps reporting off."
      : !feature.available
        ? "Your organization's policy names no collector (reporting.endpoint), so there's nothing to send to."
        : `Sends a summary of this Quayside to ${r.endpoint} ${intervalText(r.minutes ?? 60)}. It's in Labs.`,
    keywords,
    render: () =>
      lockedOff || !feature.available ? null : (
        <Button size="sm" icon={FlaskConical} onPress={turnOn}>
          Turn On in Labs
        </Button>
      ),
  };
}

/** What an organization's policy controls beyond settings, and the tools IT uses to deploy one. Read when Settings opens; nothing polls. */
export function useSection(): SettingsSection {
  const org = useOrg();
  const { data: features } = useFeatures();
  const { active } = useEngine();
  const navigate = useNavigate();
  const status = org.data;
  if (!status) {
    return {
      id,
      title: "Organization",
      rows: [
        {
          id: "org-policy",
          label: "Policy",
          hint: org.error ? `Quayside couldn't read what your organization sets: ${(org.error as unknown as { message: string }).message}` : "Reading what your organization sets…",
          keywords: WORDS,
          note: true,
          render: () => null,
        },
      ],
    };
  }

  const rules = status.allowlist.rules;
  const rows: SettingRow[] = [
    {
      id: "org-policy",
      label: "Policy",
      hint: status.managed
        ? "Your organization manages Quayside on this computer. View Policy lists every key it sets and where."
        : "No policy from your organization is in effect here. IT can deploy one with the templates at the end of this section.",
      keywords: `${WORDS} view policy registry key group policy intune mdm profile`,
      note: !status.managed,
      render: () => (status.managed ? <ViewPolicy /> : null),
    },
    {
      id: "org-registries",
      label: "Registries",
      hint: rules.length
        ? "Quayside pulls, pushes, builds and runs only from these: in the app, through the Docker API and for agents. Images already on an engine still run."
        : "Quayside uses any registry. Your organization's policy can limit them with registries.allow.",
      keywords: `${WORDS} registries registry allow allowlist allowed blocked refused docker hub mcr ghcr quay wsl containers intune check image`,
      wide: rules.length > 0,
      note: rules.length === 0,
      render: () =>
        rules.length ? (
          <>
            <RegistryRules allowlist={status.allowlist} />
            <ImageCheck allowlist={status.allowlist} engine={active?.kind ?? null} signed={!!status.signed} />
          </>
        ) : null,
    },
  ];
  if (status.signed) {
    rows.push({
      id: "org-signed",
      label: "Signed images",
      hint: status.signed.any
        ? "A container starts only from an image with a signature cosign can verify through Sigstore's public log."
        : "A container starts only from an image one of these signed. Quayside checks with cosign before the first start, and again after 7 days.",
      keywords: `${WORDS} signed signature signatures cosign sigstore keyless verify verified identity key requireSigned`,
      wide: true,
      render: () => <SignedImages status={status} />,
    });
  }
  const feature = features?.features.find((f) => f.id === "org-reporting");
  if (feature && !feature.hidden) rows.push(reportingRow(status, feature, () => navigate("/settings?section=labs&confirm=org-reporting")));
  if (status.mirror) {
    rows.push({
      id: "org-mirror",
      label: "Tool downloads",
      hint: `Quayside downloads the docker CLI, the scanners, cosign and Kubernetes' tools from ${status.mirror}, and checks each against the checksum it ships with.`,
      keywords: `${WORDS} mirror tools.mirror download downloads internal artifactory proxy offline`,
      note: true,
      render: () => null,
    });
  }
  rows.push(
    {
      id: "org-bundles",
      label: "Offline bundles",
      hint: "A bundle carries Quayside's tools, the scanners and their databases, and the images Quayside runs to a computer without internet. Create one here and install it there.",
      keywords: `${WORDS} offline bundle bundles air gap airgapped disconnected install create zip manifest checksums scanners databases k3s helper images sign signed signature key bundles.publicKey`,
      wide: true,
      render: () => <OfflineBundles status={status} />,
    },
    {
      id: "org-templates",
      label: "Templates for IT",
      hint: "Group Policy templates (ADMX and ADML), a macOS configuration profile, a Linux policy file and the MSI's properties, for every key Quayside reads.",
      keywords: `${WORDS} admx adml group policy gpo intune mobileconfig macos profile linux policy.json msi properties wix deploy`,
      render: () => <ExportTemplates />,
    },
  );
  return { id, title: "Organization", rows };
}
