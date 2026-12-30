import { TriangleExclamationPoint } from "lucide-react";
import { useEffect, useState } from "react";
import { ContainerManifest, ContainerSwitch, EngineRows } from "../../components/EngineNetwork";
import { Certificates, InspectionAction, inspectionHint, NetworkTest, ProxySettings, proxyHint, RouteLine, SignInControls, SignInDialog } from "../../components/NetworkSettings";
import { Lamp } from "../../components/status";
import { useEngine } from "../../lib/engine";
import { certificatesHint, proxyHint as containerProxyHint, useContainerNetwork, useFollowNetwork } from "../../lib/engineNetwork";
import { useT, type Translate } from "../../lib/i18n";
import { joinNames, useInspection, useNetwork, type NetworkSettings } from "../../lib/network";
import type { SettingRow, SettingsSection, SettingsGroupId } from "../types";

export const id = "network";
export const order = 75;
export const group: SettingsGroupId = "networking";
export const heading = (t: Translate) => t("settings.network.title", "Network");

export function useSection(): SettingsSection {
  const t = useT();
  const network = useNetwork();
  const inspection = useInspection();
  const { engines } = useEngine();
  const containers = useContainerNetwork();
  useFollowNetwork();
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

  const title = heading(t);
  const proxyLabel = t("settings.network.proxy.label", "Proxy");
  const proxyWords = t(
    "settings.network.proxy.keywords",
    "proxy http_proxy https_proxy no_proxy pac wpad auto-config autoconfig script corporate company firewall vpn bypass internet network",
  );
  if (!status) {
    return {
      id,
      title,
      rows: [
        {
          id: "network-proxy",
          label: proxyLabel,
          hint: network.error
            ? t("settings.network.proxy.readFailed", "Couldn't read the network settings: {{reason}}", { reason: network.error.message })
            : t("settings.network.proxy.reading", "Reading the network settings…"),
          keywords: proxyWords,
          render: () => null,
        },
      ],
    };
  }

  const current = draft ?? status.settings;
  const found = inspection.data;
  const inspected = inspectionHint(found);
  const containerWords = t(
    "settings.network.containers.keywords",
    "container containers new run compose app docker api environment variables http_proxy https_proxy no_proxy ssl_cert_file requests_ca_bundle curl_ca_bundle git_ssl_cainfo node_extra_ca_certs bundle mount",
  );
  const rows: SettingRow[] = [
    {
      id: "network-proxy",
      label: proxyLabel,
      hint: proxyHint(status, current.mode),
      keywords: proxyWords,
      wide: true,
      preview: () => <RouteLine status={status} />,
      render: () => <ProxySettings status={status} draft={current} onDraft={setDraft} />,
    },
  ];
  if (current.mode !== "off") {
    rows.push({
      id: "network-sign-in",
      label: t("settings.network.signIn.label", "Proxy sign-in"),
      hint: status.signedIn
        ? t("settings.network.signIn.signedIn", "Signed in as {{user}}. Quayside signs in to proxies that ask, with Basic sign-in.", { user: status.settings.username })
        : status.credentialStore
          ? t("settings.network.signIn.hint", "For proxies that ask for a user name and password. Windows sign-in (NTLM or Kerberos) needs a relay such as Px.")
          : t("settings.network.signIn.noStore", "Quayside can't keep passwords on this system yet."),
      keywords: t("settings.network.signIn.keywords", "proxy password user name username credentials sign in 407 basic ntlm kerberos negotiate px"),
      render: () => <SignInControls status={status} onSignIn={() => setSigningIn(true)} />,
    });
  }
  rows.push({
    id: "network-test",
    label: t("settings.network.test.label", "Test the connection"),
    hint: t("settings.network.test.hint", "Finds the proxy for Docker Hub, GitHub Container Registry and Quayside's updates, then connects to each."),
    keywords: t("settings.network.test.keywords", "test check connection reachable proxy diagnose offline"),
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
      label: t("settings.network.inspection.label", "HTTPS inspection"),
      hint: inspected,
      keywords: t("settings.network.inspection.keywords", "https tls ssl inspection intercept certificate zscaler netskope company root ca trust"),
      preview:
        found.state === "untrusted"
          ? () => <Lamp spec={{ tone: "danger", label: t("settings.network.inspection.untrusted", "Not trusted"), icon: TriangleExclamationPoint }} />
          : undefined,
      render: () => <InspectionAction inspection={found} />,
    });
  }
  rows.push(
    {
      id: "network-certificates",
      label: t("settings.network.certificates.label", "Added certificates"),
      hint: status.certificates.length
        ? t("settings.network.certificates.hint", "Quayside trusts these alongside your system's certificates, and gives the tools it runs a bundle of both.")
        : t(
            "settings.network.certificates.empty",
            "None yet. Quayside trusts the certificates your system trusts. Add your company's root certificate when its network inspects HTTPS.",
          ),
      keywords: t("settings.network.certificates.keywords", "certificate certificates ca root authority pem crt cer der tls ssl trust ssl_cert_file bundle"),
      wide: true,
      render: () => <Certificates status={status} />,
    },
    {
      id: "network-tools",
      label: t("settings.network.tools.label", "Tools"),
      hint: t("settings.network.tools.hint", "{{tools}} get the same proxy and certificates, through HTTP_PROXY, HTTPS_PROXY, NO_PROXY and SSL_CERT_FILE.", {
        tools: joinNames(status.tools),
      }),
      keywords: t("settings.network.tools.keywords", "docker kubectl helm trivy grype syft cosign environment variables tools cli"),
      note: true,
      render: () => null,
    },
    {
      id: "network-engines",
      label: t("settings.network.engines.label", "Engines"),
      hint: t(
        "settings.network.engines.hint",
        "Engines pull images through proxy settings of their own. Apply gives an engine Quayside's proxy and added certificates where Quayside runs it; the others say where to change theirs.",
      ),
      keywords: t(
        "settings.network.engines.keywords",
        "engine engines docker podman wsl containers dockerd daemon systemd drop-in containers.conf apply restart pull pulls proxy certificate certificates trust store",
      ),
      wide: true,
      render: () => <EngineRows engines={engines} />,
    },
  );
  const view = containers.data;
  if (view) {
    rows.push(
      {
        id: "network-container-proxy",
        label: t("settings.network.containerProxy.label", "Pass the proxy to new containers"),
        hint: containerProxyHint(view),
        keywords: `${containerWords} ${t("settings.network.containerProxy.keywords", "proxy")}`,
        render: () => <ContainerSwitch view={view} which="proxy" />,
      },
      {
        id: "network-container-certificates",
        label: t("settings.network.containerCertificates.label", "Trust added certificates in new containers"),
        hint: certificatesHint(view),
        keywords: `${containerWords} ${t("settings.network.containerCertificates.keywords", "certificate certificates ca root trust java")}`,
        render: () => <ContainerSwitch view={view} which="certificates" />,
      },
    );
    if (view.variables.length) {
      rows.push({
        id: "network-container-manifest",
        label: t("settings.network.containerManifest.label", "What new containers get"),
        hint: t(
          "settings.network.containerManifest.hint",
          "Each proxy variable comes in lower case too. A container that sets one of these keeps its own, and containers made earlier keep what they had.",
        ),
        keywords: containerWords,
        wide: true,
        render: () => <ContainerManifest view={view} />,
      });
    }
  } else {
    rows.push({
      id: "network-container-proxy",
      label: t("settings.network.newContainers.label", "New containers"),
      hint: containers.error
        ? t("settings.network.newContainers.failed", "Quayside couldn't read what new containers get.")
        : t("settings.network.newContainers.reading", "Reading what new containers get…"),
      keywords: containerWords,
      note: true,
      render: () => null,
    });
  }
  return { id, title, rows };
}
