import { TriangleExclamationPoint } from "lucide-react";
import { useEffect, useState } from "react";
import { Certificates, InspectionAction, inspectionHint, NetworkTest, ProxySettings, proxyHint, RouteLine, SignInControls, SignInDialog } from "../../components/NetworkSettings";
import { Lamp } from "../../components/status";
import { joinNames, useInspection, useNetwork, type NetworkSettings } from "../../lib/network";
import type { SettingRow, SettingsSection } from "../types";

export const id = "network";
export const order = 75;

const PROXY_WORDS = "proxy http_proxy https_proxy no_proxy pac wpad auto-config autoconfig script corporate company firewall vpn bypass internet network";

export function useSection(): SettingsSection {
  const network = useNetwork();
  const inspection = useInspection();
  const [draft, setDraft] = useState<NetworkSettings | null>(null);
  const [signingIn, setSigningIn] = useState(false);
  const status = network.data;
  const saved = status?.settings;
  const savedKey = saved ? JSON.stringify(saved) : "";
  // A save (here or from a policy change) resets what's being typed to what's in effect.
  useEffect(() => {
    if (saved) setDraft(saved);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [savedKey]);

  if (!status) {
    return {
      id,
      title: "Network",
      rows: [
        {
          id: "network-proxy",
          label: "Proxy",
          hint: network.error ? `Couldn't read the network settings: ${network.error.message}` : "Reading the network settings…",
          keywords: PROXY_WORDS,
          render: () => null,
        },
      ],
    };
  }

  const current = draft ?? status.settings;
  const found = inspection.data;
  const inspected = inspectionHint(found);
  const rows: SettingRow[] = [
    {
      id: "network-proxy",
      label: "Proxy",
      hint: proxyHint(status, current.mode),
      keywords: PROXY_WORDS,
      wide: true,
      preview: () => <RouteLine status={status} />,
      render: () => <ProxySettings status={status} draft={current} onDraft={setDraft} />,
    },
  ];
  if (current.mode !== "off") {
    rows.push({
      id: "network-sign-in",
      label: "Proxy sign-in",
      hint: status.signedIn
        ? `Signed in as ${status.settings.username}. Quayside signs in to proxies that ask, with Basic sign-in.`
        : status.credentialStore
          ? "For proxies that ask for a user name and password. Windows sign-in (NTLM or Kerberos) needs a relay such as Px."
          : "Quayside can't keep passwords on this system yet.",
      keywords: "proxy password user name username credentials sign in 407 basic ntlm kerberos negotiate px",
      render: () => <SignInControls status={status} onSignIn={() => setSigningIn(true)} />,
    });
  }
  rows.push({
    id: "network-test",
    label: "Test the connection",
    hint: "Finds the proxy for Docker Hub, GitHub Container Registry and Quayside's updates, then connects to each.",
    keywords: "test check connection reachable proxy diagnose offline",
    wide: true,
    render: () => (
      <>
        <NetworkTest status={status} draft={current} onSignIn={() => setSigningIn(true)} />
        <SignInDialog isOpen={signingIn} onOpenChange={setSigningIn} username={status.settings.username} />
      </>
    ),
  });
  if (found && inspected) {
    rows.push({
      id: "network-inspection",
      label: "HTTPS inspection",
      hint: inspected,
      keywords: "https tls ssl inspection intercept certificate zscaler netskope company root ca trust",
      preview: found.state === "untrusted" ? () => <Lamp spec={{ tone: "danger", label: "Not trusted", icon: TriangleExclamationPoint }} /> : undefined,
      render: () => <InspectionAction inspection={found} />,
    });
  }
  rows.push(
    {
      id: "network-certificates",
      label: "Added certificates",
      hint: status.certificates.length
        ? "Quayside trusts these alongside your system's certificates, and gives the tools it runs a bundle of both."
        : "None yet. Quayside trusts the certificates your system trusts. Add your company's root certificate when its network inspects HTTPS.",
      keywords: "certificate certificates ca root authority pem crt cer der tls ssl trust ssl_cert_file bundle",
      wide: true,
      render: () => <Certificates status={status} />,
    },
    {
      id: "network-tools",
      label: "Tools",
      hint: `${joinNames(status.tools)} get the same proxy and certificates, through HTTP_PROXY, HTTPS_PROXY, NO_PROXY and SSL_CERT_FILE.`,
      keywords: "docker kubectl helm trivy grype syft cosign environment variables tools cli",
      note: true,
      render: () => null,
    },
  );
  return { id, title: "Network", rows };
}
