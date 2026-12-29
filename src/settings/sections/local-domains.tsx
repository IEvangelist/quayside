import { FlaskConical, ListPlus } from "lucide-react";
import { useState } from "react";
import { useNavigate } from "react-router";
import { AuthorityActions, AuthorityFacts, DomainsSetup, HostsDialog, KEY_STORE, NamesList } from "../../components/LocalDomains";
import { Button } from "../../components/ui";
import { useFeatures } from "../../lib/features";
import { useDomains, type DomainsStatus } from "../../lib/localDomains";
import type { SettingRow, SettingsSection } from "../types";

export const id = "local-domains";
export const order = 77;

const KEYWORDS = "local domains localhost https tls ssl certificate authority ca trust names proxy reverse proxy port 80 443 hosts file dev.quayside.domain label";

function HostsButton({ status }: { status: DomainsStatus }) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <Button size="sm" icon={ListPlus} onPress={() => setOpen(true)} isDisabled={status.routes.length === 0}>
        Show Hosts Lines…
      </Button>
      <HostsDialog status={status} isOpen={open} onOpenChange={setOpen} />
    </>
  );
}

function authorityRow(status: DomainsStatus): SettingRow {
  return {
    id: "local-domains-authority",
    label: "Certificate authority",
    hint: `It signs a certificate for each name, and only for names under .localhost. Its key stays in ${KEY_STORE[status.os]}. Remove takes it out of this computer's trusted roots and deletes it.`,
    keywords: `${KEYWORDS} remove delete fingerprint sha-256 keychain credential manager`,
    preview: () => <AuthorityFacts status={status} />,
    render: () => <AuthorityActions status={status} />,
  };
}

/** Settings > Local domains: setup, names, the certificate authority and the hosts file while `local-domains` is on; how to turn it on while it's off. */
export function useSection(): SettingsSection | null {
  const { data: features } = useFeatures();
  const navigate = useNavigate();
  const feature = features?.features.find((f) => f.id === "local-domains");
  // While it's off, an authority made before can still be removed.
  const { data: status } = useDomains({ whenOff: true });
  if (!feature || feature.hidden || !feature.shipped) return null;
  if (!feature.active) {
    const locked = feature.lock?.by === "policy" && feature.lock.rule !== "on";
    return {
      id,
      title: "Local domains",
      rows: [
        {
          id: "local-domains-off",
          label: "Local domains",
          tag: "Off",
          hint: locked
            ? "Your organization's policy keeps local domains off, so they can't be turned on here."
            : !feature.available && feature.reason
              ? `Local domains can't run here: ${feature.reason}.`
              : "Opens each container that publishes a web port at a name such as web.shop.localhost, over HTTPS, through Quayside on this computer. It's in Labs.",
          keywords: `${KEYWORDS} labs`,
          render: () =>
            locked || !feature.available ? null : (
              <Button size="sm" icon={FlaskConical} onPress={() => navigate("/settings?section=labs&confirm=local-domains")}>
                Turn On Local Domains…
              </Button>
            ),
        },
        ...(status?.authority ? [authorityRow(status)] : []),
      ],
    };
  }
  // Until the backend says the listeners are up, the status read while off would read as failures.
  if (!status?.on) return { id, title: "Local domains", rows: [{ id: "local-domains-loading", label: "Local domains", hint: "Starting…", note: true, render: () => null }] };
  return {
    id,
    title: "Local domains",
    rows: [
      {
        id: "local-domains-setup",
        label: "Setup",
        hint: "Quayside listens on this computer only, makes a certificate authority, and opens each name through its own listener.",
        keywords: KEYWORDS,
        wide: true,
        render: () => <DomainsSetup status={status} />,
      },
      {
        id: "local-domains-names",
        label: "Names",
        hint: "Every running container that publishes a web port gets one. A dev.quayside.domain label adds your own, such as docs.localhost, or *.docs.localhost for every name under it.",
        keywords: `${KEYWORDS} wildcard service app container`,
        wide: true,
        render: () => <NamesList status={status} />,
      },
      ...(status.authority ? [authorityRow(status)] : []),
      {
        id: "local-domains-hosts",
        label: "Other programs",
        hint: "Browsers and curl send every .localhost name to this computer. Programs that ask the system may not know them; the hosts file tells it, and needs an administrator to change.",
        keywords: `${KEYWORDS} hosts etc resolver dns getaddrinfo sdk node python dotnet`,
        render: () => <HostsButton status={status} />,
      },
    ],
  };
}
