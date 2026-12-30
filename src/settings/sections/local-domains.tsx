import { FlaskConical, ListPlus } from "lucide-react";
import { useState } from "react";
import { useNavigate } from "react-router";
import { AuthorityActions, AuthorityFacts, DomainsSetup, HostsDialog, KEY_STORE, NamesList } from "../../components/LocalDomains";
import { Button } from "../../components/ui";
import { useFeatures, type FeatureId } from "../../lib/features";
import { useT, type Translate } from "../../lib/i18n";
import { useDomains, type DomainsStatus } from "../../lib/localDomains";
import type { SettingRow, SettingsSection, SettingsGroupId } from "../types";

export const id = "local-domains";
export const order = 77;
export const group: SettingsGroupId = "networking";
export const heading = (t: Translate) => t("settings.localDomains.title", "Local domains");
export const flag: FeatureId = "local-domains";

function HostsButton({ status }: { status: DomainsStatus }) {
  const t = useT();
  const [open, setOpen] = useState(false);
  return (
    <>
      <Button size="sm" icon={ListPlus} onPress={() => setOpen(true)} isDisabled={status.routes.length === 0}>
        {t("settings.localDomains.hosts.button", "Show Hosts Lines…")}
      </Button>
      <HostsDialog status={status} isOpen={open} onOpenChange={setOpen} />
    </>
  );
}

function authorityRow(status: DomainsStatus, t: Translate, keywords: string): SettingRow {
  return {
    id: "local-domains-authority",
    label: t("settings.localDomains.authority.label", "Certificate authority"),
    hint: t(
      "settings.localDomains.authority.hint",
      "It signs a certificate for each name, and only for names under .localhost. Its key stays in {{store}}. Remove takes it out of this computer's trusted roots and deletes it.",
      { store: KEY_STORE[status.os] },
    ),
    keywords: `${keywords} ${t("settings.localDomains.authority.keywords", "remove delete fingerprint sha-256 keychain credential manager")}`,
    preview: () => <AuthorityFacts status={status} />,
    render: () => <AuthorityActions status={status} />,
  };
}

/**
 * Settings > Local domains: setup, names, the certificate authority and the hosts file while
 * `local-domains` is on. Off, Labs lists it instead, and the section shows only to remove a
 * certificate authority made while it was on.
 */
export function useSection(): SettingsSection | null {
  const t = useT();
  const { data: features } = useFeatures();
  const navigate = useNavigate();
  const feature = features?.features.find((f) => f.id === flag);
  // While it's off, an authority made before can still be removed.
  const { data: status } = useDomains({ whenOff: true });
  if (!feature || feature.hidden || !feature.shipped) return null;
  if (!feature.active && !status?.authority) return null;
  const title = heading(t);
  const keywords = t(
    "settings.localDomains.keywords",
    "local domains localhost https tls ssl certificate authority ca trust names proxy reverse proxy port 80 443 hosts file dev.quayside.domain label",
  );
  if (!feature.active) {
    const locked = feature.lock?.by === "policy" && feature.lock.rule !== "on";
    return {
      id,
      title,
      rows: [
        {
          id: "local-domains-off",
          label: title,
          tag: t("settings.localDomains.off.tag", "Off"),
          hint: locked
            ? t("settings.localDomains.off.locked", "Your organization's policy keeps local domains off, so they can't be turned on here.")
            : !feature.available && feature.reason
              ? t("settings.localDomains.off.unavailable", "Local domains can't run here: {{reason}}.", { reason: feature.reason })
              : t(
                  "settings.localDomains.off.hint",
                  "Opens each container that publishes a web port at a name such as web.shop.localhost, over HTTPS, through Quayside on this computer. It's in Labs.",
                ),
          keywords: `${keywords} ${t("settings.localDomains.off.keywords", "labs")}`,
          render: () =>
            locked || !feature.available ? null : (
              <Button size="sm" icon={FlaskConical} onPress={() => navigate("/settings?section=labs&confirm=local-domains")}>
                {t("settings.localDomains.off.turnOn", "Turn On Local Domains…")}
              </Button>
            ),
        },
        ...(status?.authority ? [authorityRow(status, t, keywords)] : []),
      ],
    };
  }
  // Until the backend says the listeners are up, the status read while off would read as failures.
  if (!status?.on) return { id, title, rows: [{ id: "local-domains-loading", label: title, hint: t("settings.localDomains.loading.hint", "Starting…"), note: true, render: () => null }] };
  return {
    id,
    title,
    rows: [
      {
        id: "local-domains-setup",
        label: t("settings.localDomains.setup.label", "Setup"),
        hint: t("settings.localDomains.setup.hint", "Quayside listens on this computer only, makes a certificate authority, and opens each name through its own listener."),
        keywords,
        wide: true,
        render: () => <DomainsSetup status={status} />,
      },
      {
        id: "local-domains-names",
        label: t("settings.localDomains.names.label", "Names"),
        hint: t(
          "settings.localDomains.names.hint",
          "Every running container that publishes a web port gets one. A dev.quayside.domain label adds your own, such as docs.localhost, or *.docs.localhost for every name under it.",
        ),
        keywords: `${keywords} ${t("settings.localDomains.names.keywords", "wildcard service app container")}`,
        wide: true,
        render: () => <NamesList status={status} />,
      },
      ...(status.authority ? [authorityRow(status, t, keywords)] : []),
      {
        id: "local-domains-hosts",
        label: t("settings.localDomains.hosts.label", "Other programs"),
        hint: t(
          "settings.localDomains.hosts.hint",
          "Browsers and curl send every .localhost name to this computer. Programs that ask the system may not know them; the hosts file tells it, and needs an administrator to change.",
        ),
        keywords: `${keywords} ${t("settings.localDomains.hosts.keywords", "hosts etc resolver dns getaddrinfo sdk node python dotnet")}`,
        render: () => <HostsButton status={status} />,
      },
    ],
  };
}
