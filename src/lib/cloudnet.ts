/** Cloud networks: site-to-site links from a container network (`src-tauri/src/cloudnet`). */
import { t } from "./i18n";

export type CloudProtocol = "wireguard" | "ipsec";
export type CloudProvider = "azure" | "aws" | "gcp" | "selfHosted";
export type LinkState = "stopped" | "starting" | "connecting" | "connected" | "failed";

export interface CloudLink {
  id: string;
  name: string;
  engine: string;
  network: string;
  provider: CloudProvider;
  protocol: CloudProtocol;
  endpoint: string;
  remoteCidrs: string[];
  dnsServers: string[];
  dnsDomains: string[];
  tunnelAddress?: string;
  peerPublicKey?: string;
  /** This side's WireGuard public key, which the far side needs. */
  publicKey?: string;
  localId?: string;
  remoteId?: string;
  createdMs: number;
}

export interface LinkStatus {
  state: LinkState;
  message: string | null;
  gatewayIp: string | null;
  handshakeSecsAgo: number | null;
  rxBytes: number | null;
  txBytes: number | null;
}

export interface MemberResult {
  name: string;
  routed: boolean;
  /** `null` when the link has no private DNS. */
  dns: boolean | null;
  note: string | null;
}

export interface LinkView extends CloudLink {
  status: LinkStatus;
  hasPresharedKey: boolean;
  members: MemberResult[];
}

export type CloudNetworks = ({ support: "available" } | { support: "unsupported"; reason: string }) & { links: LinkView[] };

/** What the form sends. Secrets left `undefined` keep the saved one. */
export interface LinkDraft {
  id?: string;
  name: string;
  network: string;
  provider: CloudProvider;
  protocol: CloudProtocol;
  endpoint: string;
  remoteCidrs: string[];
  dnsServers: string[];
  dnsDomains: string[];
  tunnelAddress?: string;
  peerPublicKey?: string;
  localId?: string;
  remoteId?: string;
  presharedKey?: string;
  psk?: string;
}

export interface ConnectOutcome {
  status: LinkStatus;
  members: MemberResult[];
}

export const PROVIDERS: { id: CloudProvider; label: string; protocol: CloudProtocol; guide: string }[] = [
  // i18n-ignore-start: cloud names
  { id: "azure", label: "Azure", protocol: "ipsec", guide: "azure" },
  { id: "aws", label: "AWS", protocol: "ipsec", guide: "aws" },
  { id: "gcp", label: "Google Cloud", protocol: "ipsec", guide: "google-cloud" },
  // i18n-ignore-end
  { id: "selfHosted", get label() { return t("cloudnet.provider.selfHosted", "Self-hosted"); }, protocol: "wireguard", guide: "self-hosted" },
];

/** Splits a field of ranges, servers or domains on commas, spaces and new lines. */
export const splitList = (text: string) =>
  text
    .split(/[\s,]+/)
    .map((s) => s.trim())
    .filter(Boolean);
