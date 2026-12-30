import { FlaskConical } from "lucide-react";
import { useNavigate } from "react-router";
import { ExportTemplates, ImageCheck, OfflineBundles, RegistryRules, ReportingPanel, SignedImages } from "../../components/Organization";
import { ViewPolicy } from "../../components/PolicyDialog";
import { Button } from "../../components/ui";
import { useEngine } from "../../lib/engine";
import { useFeatures, type Feature } from "../../lib/features";
import { useT, type Translate } from "../../lib/i18n";
import { intervalText, useOrg, type OrgStatus } from "../../lib/org";
import type { SettingRow, SettingsSection, SettingsGroupId } from "../types";

export const id = "organization";
export const order = 15;
export const group: SettingsGroupId = "organization";
export const heading = (t: Translate) => t("settings.organization.title", "Organization");

function reportingRow(t: Translate, words: string, status: OrgStatus, feature: Feature, turnOn: () => void): SettingRow {
  const r = status.reporting;
  const label = t("settings.organization.orgReporting.label", "Organization reporting");
  const keywords = `${words} ${t("settings.organization.orgReporting.keywords", "reporting report reports opentelemetry otlp collector metrics telemetry compliance inventory what was sent labs")}`;
  const interval = intervalText(r.minutes ?? 60);
  if (feature.active) {
    return {
      id: "org-reporting",
      label,
      hint: r.names
        ? t("settings.organization.orgReporting.hintNames", "Quayside sends its version, engines, flags, counts and vulnerability totals {{interval}}. Names go too, as your organization's policy asks.", { interval })
        : t("settings.organization.orgReporting.hint", "Quayside sends its version, engines, flags, counts and vulnerability totals {{interval}}. Names stay on this computer.", { interval }),
      keywords,
      wide: true,
      render: () => <ReportingPanel reporting={r} />,
    };
  }
  const lockedOff = feature.lock?.by === "policy" && feature.lock.rule !== "on";
  return {
    id: "org-reporting",
    label,
    tag: t("settings.organization.orgReporting.tag", "Off"),
    hint: lockedOff
      ? t("settings.organization.orgReporting.lockedOff", "Your organization's policy keeps reporting off.")
      : !feature.available
        ? t("settings.organization.orgReporting.noCollector", "Your organization's policy names no collector (reporting.endpoint), so there's nothing to send to.")
        : t("settings.organization.orgReporting.labs", "Sends a summary of this Quayside to {{endpoint}} {{interval}}. It's in Labs.", { endpoint: String(r.endpoint), interval }),
    keywords,
    render: () =>
      lockedOff || !feature.available ? null : (
        <Button size="sm" icon={FlaskConical} onPress={turnOn}>
          {t("settings.organization.orgReporting.turnOn", "Turn On in Labs")}
        </Button>
      ),
  };
}

/** What an organization's policy controls beyond settings, and the tools IT uses to deploy one. Read when Settings opens; nothing polls. */
export function useSection(): SettingsSection {
  const t = useT();
  const org = useOrg();
  const { data: features } = useFeatures();
  const { active } = useEngine();
  const navigate = useNavigate();
  const status = org.data;
  const title = heading(t);
  const words = t("settings.organization.keywords", "organization company enterprise it admin administrator policy managed");
  const policyLabel = t("settings.organization.orgPolicy.label", "Policy");
  if (!status) {
    return {
      id,
      title,
      rows: [
        {
          id: "org-policy",
          label: policyLabel,
          hint: org.error
            ? t("settings.organization.orgPolicy.error", "Quayside couldn't read what your organization sets: {{error}}", { error: (org.error as unknown as { message: string }).message })
            : t("settings.organization.orgPolicy.reading", "Reading what your organization sets…"),
          keywords: words,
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
      label: policyLabel,
      hint: status.managed
        ? t("settings.organization.orgPolicy.managed", "Your organization manages Quayside on this computer. View Policy lists every key it sets and where.")
        : t("settings.organization.orgPolicy.unmanaged", "No policy from your organization is in effect here. IT can deploy one with the templates at the end of this section."),
      keywords: `${words} ${t("settings.organization.orgPolicy.keywords", "view policy registry key group policy intune mdm profile")}`,
      note: !status.managed,
      render: () => (status.managed ? <ViewPolicy /> : null),
    },
    {
      id: "org-registries",
      label: t("settings.organization.orgRegistries.label", "Registries"),
      hint: rules.length
        ? t(
            "settings.organization.orgRegistries.hint",
            "Quayside pulls, pushes, builds and runs only from these: in the app, through the Docker API and for agents. Images already on an engine still run.",
          )
        : t("settings.organization.orgRegistries.any", "Quayside uses any registry. Your organization's policy can limit them with registries.allow."),
      keywords: `${words} ${t("settings.organization.orgRegistries.keywords", "registries registry allow allowlist allowed blocked refused docker hub mcr ghcr quay wsl containers intune check image")}`,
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
      label: t("settings.organization.orgSigned.label", "Signed images"),
      hint: status.signed.any
        ? t("settings.organization.orgSigned.any", "A container starts only from an image with a signature cosign can verify through Sigstore's public log.")
        : t("settings.organization.orgSigned.hint", "A container starts only from an image one of these signed. Quayside checks with cosign before the first start, and again after 7 days."),
      keywords: `${words} ${t("settings.organization.orgSigned.keywords", "signed signature signatures cosign sigstore keyless verify verified identity key requireSigned")}`,
      wide: true,
      render: () => <SignedImages status={status} />,
    });
  }
  const feature = features?.features.find((f) => f.id === "org-reporting");
  if (feature && !feature.hidden) rows.push(reportingRow(t, words, status, feature, () => navigate("/settings?section=labs&confirm=org-reporting")));
  if (status.mirror) {
    rows.push({
      id: "org-mirror",
      label: t("settings.organization.orgMirror.label", "Tool downloads"),
      hint: t(
        "settings.organization.orgMirror.hint",
        "Quayside downloads the docker CLI, the scanners, cosign and Kubernetes' tools from {{mirror}}, and checks each against the checksum it ships with.",
        { mirror: status.mirror },
      ),
      keywords: `${words} ${t("settings.organization.orgMirror.keywords", "mirror tools.mirror download downloads internal artifactory proxy offline")}`,
      note: true,
      render: () => null,
    });
  }
  rows.push(
    {
      id: "org-bundles",
      label: t("settings.organization.orgBundles.label", "Offline bundles"),
      hint: t(
        "settings.organization.orgBundles.hint",
        "A bundle carries Quayside's tools, the scanners and their databases, and the images Quayside runs to a computer without internet. Create one here and install it there.",
      ),
      keywords: `${words} ${t(
        "settings.organization.orgBundles.keywords",
        "offline bundle bundles air gap airgapped disconnected install create zip manifest checksums scanners databases k3s helper images sign signed signature key bundles.publicKey",
      )}`,
      wide: true,
      render: () => <OfflineBundles status={status} />,
    },
    {
      id: "org-templates",
      label: t("settings.organization.orgTemplates.label", "Templates for IT"),
      hint: t(
        "settings.organization.orgTemplates.hint",
        "Group Policy templates (ADMX and ADML), a macOS configuration profile, a Linux policy file and the MSI's properties, for every key Quayside reads.",
      ),
      keywords: `${words} ${t("settings.organization.orgTemplates.keywords", "admx adml group policy gpo intune mobileconfig macos profile linux policy.json msi properties wix deploy")}`,
      render: () => <ExportTemplates />,
    },
  );
  return { id, title, rows };
}
