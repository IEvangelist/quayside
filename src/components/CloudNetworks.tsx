import { useQuery, useQueryClient } from "@tanstack/react-query";
import { openUrl } from "@tauri-apps/plugin-opener";
import { ChevronDown, Circle, CircleCheck, CircleDashed, CircleX, Cloud, ExternalLink, LoaderCircle, Pencil, Plug, Plus, RefreshCw, Trash, TriangleExclamationPoint, Unplug } from "lucide-react";
import { useEffect, useState } from "react";
import { Button as AriaButton, Input, Label, Link, ListBox, ListBoxItem, Popover, Select, SelectValue, Text, TextField, type Key } from "react-aria-components";
import { CopyButton } from "./DetailLayout";
import { Lamp, type LampSpec } from "./status";
import { Banner, Button, FormDialog, IconButton, Segmented } from "./ui";
import { api, engineNames, type EngineErrorPayload } from "../lib/api";
import { useActivity } from "../lib/activity";
import { PROVIDERS, splitList, type CloudProtocol, type CloudProvider, type LinkDraft, type LinkState, type LinkView, type MemberResult } from "../lib/cloudnet";
import { DOCS_URL } from "../lib/docs";
import { useActiveKind } from "../lib/engine";
import { formatBytes, pluralize } from "../lib/format";
import { useNetworks } from "../lib/queries";
import { useUi } from "../lib/ui";

const GUIDE = `${DOCS_URL}cloud-networks`;

function linkLamp(state: LinkState): LampSpec {
  switch (state) {
    case "connected":
      return { tone: "ok", label: "Connected", icon: CircleCheck };
    case "connecting":
      return { tone: "warn", label: "Waiting for the far side", icon: LoaderCircle, spin: true };
    case "starting":
      return { tone: "warn", label: "Starting", icon: LoaderCircle, spin: true };
    case "failed":
      return { tone: "danger", label: "Failed", icon: CircleX };
    default:
      return { tone: "idle", label: "Not connected", icon: Circle };
  }
}

const PROTOCOLS: { id: CloudProtocol; label: string }[] = [
  { id: "ipsec", label: "IPsec (IKEv2)" },
  { id: "wireguard", label: "WireGuard" },
];

/** Where to find each value in the provider's own console, shown under the fields. */
const HINTS: Record<CloudProvider, { endpoint: string; dns: string }> = {
  azure: { endpoint: "The public IP of your virtual network gateway.", dns: "An Azure DNS Private Resolver inbound endpoint, for zones like privatelink.database.windows.net." },
  aws: { endpoint: "Tunnel 1's outside IP address from the Site-to-Site VPN connection.", dns: "A Route 53 Resolver inbound endpoint, for your private hosted zones." },
  gcp: { endpoint: "The Cloud VPN gateway interface's public IP.", dns: "An inbound DNS server policy address, for your private zones." },
  selfHosted: { endpoint: "The host and port of your WireGuard peer, like vpn.example.com:51820.", dns: "A DNS server on the far network, for its private zones." },
};

const emptyDraft = (): LinkDraft => ({ name: "", network: "", provider: "azure", protocol: "ipsec", endpoint: "", remoteCidrs: [], dnsServers: [], dnsDomains: [] });

function LinkDialog({ editing, isOpen, onClose }: { editing: LinkView | null; isOpen: boolean; onClose: () => void }) {
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  const networks = useNetworks();
  const choices = (networks.data ?? []).filter((n) => n.name !== "host" && n.name !== "none");
  const [draft, setDraft] = useState<LinkDraft>(emptyDraft);
  const [ranges, setRanges] = useState("");
  const [dnsServers, setDnsServers] = useState("");
  const [dnsDomains, setDnsDomains] = useState("");
  const [secret, setSecret] = useState("");
  const [error, setError] = useState<EngineErrorPayload | null>(null);
  const [pending, setPending] = useState(false);

  useEffect(() => {
    if (!isOpen) return;
    const start = editing ? { ...editing, presharedKey: undefined, psk: undefined } : emptyDraft();
    setDraft(start);
    setRanges(start.remoteCidrs.join(", "));
    setDnsServers(start.dnsServers.join(", "));
    setDnsDomains(start.dnsDomains.join(", "));
    setSecret("");
    setError(null);
  }, [isOpen, editing]);

  const set = (patch: Partial<LinkDraft>) => setDraft((d) => ({ ...d, ...patch }));
  const wireguard = draft.protocol === "wireguard";
  const hint = HINTS[draft.provider];
  const keepSecret = !!editing && editing.protocol === draft.protocol && (wireguard ? editing.hasPresharedKey : true);

  return (
    <FormDialog
      isOpen={isOpen}
      onOpenChange={(o) => !o && !pending && onClose()}
      title={editing ? `Edit ${editing.name}` : "Add a Cloud Network"}
      submitLabel={editing ? "Save" : "Add"}
      isPending={pending}
      onSubmit={async () => {
        setPending(true);
        setError(null);
        try {
          const secrets = wireguard ? { presharedKey: secret || undefined } : { psk: secret || undefined };
          const saved = await api.cloudLinkSave(engine, {
            ...draft,
            id: editing?.id,
            remoteCidrs: splitList(ranges),
            dnsServers: splitList(dnsServers),
            dnsDomains: splitList(dnsDomains),
            ...secrets,
          });
          setSecret("");
          void queryClient.invalidateQueries({ queryKey: [engine, "cloudnet"] });
          notify({ tone: "ok", title: editing ? `Saved ${saved.name}` : `Added ${saved.name}`, description: editing ? "Connect again to use the new settings." : undefined }, "success");
          onClose();
          return true;
        } catch (e) {
          setError(e as EngineErrorPayload);
          return false;
        } finally {
          setPending(false);
        }
      }}
    >
      {error && (
        <Banner tone="danger" icon={TriangleExclamationPoint} title="Couldn't save">
          {error.message}
        </Banner>
      )}
      <TextField className="field" value={draft.name} onChange={(name) => set({ name })} name="cloud-name" autoFocus isRequired>
        <Label className="field-label">Name</Label>
        <Input className="input" placeholder="Like Azure dev" autoComplete="off" />
      </TextField>
      <div className="field">
        <span className="field-label" id="cloud-provider">
          Cloud
        </span>
        <Segmented<CloudProvider>
          label="Cloud"
          value={draft.provider}
          onChange={(provider) => set({ provider, protocol: PROVIDERS.find((p) => p.id === provider)!.protocol })}
          options={PROVIDERS.map((p) => ({ id: p.id, label: p.label }))}
        />
        <Link className="link cloudnet-guide" onPress={() => void openUrl(`${GUIDE}#${PROVIDERS.find((p) => p.id === draft.provider)!.guide}`)}>
          Setup guide for {PROVIDERS.find((p) => p.id === draft.provider)!.label} <ExternalLink size={12} aria-hidden="true" />
        </Link>
      </div>
      <div className="field">
        <span className="field-label">Protocol</span>
        <Segmented<CloudProtocol> label="Protocol" value={draft.protocol} onChange={(protocol) => set({ protocol })} options={PROTOCOLS} />
      </div>
      <Select className="field" selectedKey={draft.network || null} onSelectionChange={(k: Key | null) => set({ network: k == null ? "" : String(k) })} placeholder="Choose a network…" isRequired>
        <Label className="field-label">Container network</Label>
        <AriaButton className="input select-trigger">
          <SelectValue>{({ selectedText, isPlaceholder }) => <span className={isPlaceholder ? "subtle" : undefined}>{isPlaceholder ? "Choose a network…" : selectedText}</span>}</SelectValue>
          <ChevronDown size={14} aria-hidden="true" className="subtle" />
        </AriaButton>
        <Text slot="description" className="field-description">
          Every running container on it reaches the cloud through the gateway.
        </Text>
        <Popover className="popover" placement="bottom start">
          <ListBox className="menu" items={choices.map((n) => ({ ...n, id: n.name }))}>
            {(n) => (
              <ListBoxItem id={n.name} className="menu-item" textValue={n.name}>
                <span className="menu-item-label">{n.name}</span>
                <span className="menu-item-hint mono">{n.driver}</span>
              </ListBoxItem>
            )}
          </ListBox>
        </Popover>
      </Select>
      <TextField className="field" value={draft.endpoint} onChange={(endpoint) => set({ endpoint })} name="cloud-endpoint" isRequired>
        <Label className="field-label">{wireguard ? "Peer endpoint" : "Cloud VPN gateway address"}</Label>
        <Input className="input mono" placeholder={wireguard ? "vpn.example.com:51820" : "20.10.30.40"} spellCheck={false} autoComplete="off" />
        <Text slot="description" className="field-description">
          {wireguard && draft.provider !== "selfHosted" ? "The public address and port of the WireGuard relay VM in your cloud network." : hint.endpoint}
        </Text>
      </TextField>
      <TextField className="field" value={ranges} onChange={setRanges} name="cloud-ranges" isRequired>
        <Label className="field-label">Cloud address ranges</Label>
        <Input className="input mono" placeholder="10.1.0.0/16, 10.2.0.0/24" spellCheck={false} autoComplete="off" />
        <Text slot="description" className="field-description">
          The private ranges to reach through the tunnel. Separate them with commas.
        </Text>
      </TextField>
      {wireguard ? (
        <>
          <TextField className="field" value={draft.tunnelAddress ?? ""} onChange={(tunnelAddress) => set({ tunnelAddress })} name="cloud-tunnel" isRequired>
            <Label className="field-label">Tunnel address</Label>
            <Input className="input mono" placeholder="10.99.0.2/32" spellCheck={false} autoComplete="off" />
            <Text slot="description" className="field-description">
              This side's address inside the tunnel, as the peer's AllowedIPs lists it.
            </Text>
          </TextField>
          <TextField className="field" value={draft.peerPublicKey ?? ""} onChange={(peerPublicKey) => set({ peerPublicKey })} name="cloud-peer-key" isRequired>
            <Label className="field-label">Peer public key</Label>
            <Input className="input mono" placeholder="44 characters ending in =" spellCheck={false} autoComplete="off" />
          </TextField>
          <TextField className="field" value={secret} onChange={setSecret} name="cloud-preshared" type="password">
            <Label className="field-label">Preshared key</Label>
            <Input className="input mono" autoComplete="off" placeholder={keepSecret ? "Saved; leave blank to keep it" : "Optional"} />
            <Text slot="description" className="field-description">
              Quayside keeps it in your system's credential store. Quayside makes this side's key pair when you save, and shows the public key to give the peer.
            </Text>
          </TextField>
        </>
      ) : (
        <>
          <TextField className="field" value={draft.localId ?? ""} onChange={(localId) => set({ localId })} name="cloud-local-id" isRequired>
            <Label className="field-label">This site's public IP</Label>
            <Input className="input mono" placeholder="203.0.113.7" spellCheck={false} autoComplete="off" />
            <Text slot="description" className="field-description">
              The address the cloud sees for this PC, which you entered as the local or customer gateway. Find it with <span className="mono">curl ifconfig.me</span>.
            </Text>
          </TextField>
          <TextField className="field" value={draft.remoteId ?? ""} onChange={(remoteId) => set({ remoteId })} name="cloud-remote-id">
            <Label className="field-label">Cloud gateway's ID</Label>
            <Input className="input mono" placeholder="Optional; the gateway address when blank" spellCheck={false} autoComplete="off" />
          </TextField>
          <TextField className="field" value={secret} onChange={setSecret} name="cloud-psk" type="password" isRequired={!keepSecret}>
            <Label className="field-label">Shared key</Label>
            <Input className="input mono" autoComplete="off" placeholder={keepSecret ? "Saved; leave blank to keep it" : undefined} />
            <Text slot="description" className="field-description">
              The preshared key on the cloud's VPN connection. Quayside keeps it in your system's credential store.
            </Text>
          </TextField>
        </>
      )}
      <TextField className="field" value={dnsServers} onChange={setDnsServers} name="cloud-dns">
        <Label className="field-label">Private DNS server</Label>
        <Input className="input mono" placeholder="Optional, like 10.1.0.4" spellCheck={false} autoComplete="off" />
        <Text slot="description" className="field-description">
          {hint.dns}
        </Text>
      </TextField>
      <TextField className="field" value={dnsDomains} onChange={setDnsDomains} name="cloud-domains">
        <Label className="field-label">Private DNS domains</Label>
        <Input className="input mono" placeholder="privatelink.database.windows.net, internal.example" spellCheck={false} autoComplete="off" />
        <Text slot="description" className="field-description">
          Names in these domains go to the private DNS server. Every other name resolves as before.
        </Text>
      </TextField>
    </FormDialog>
  );
}

function Members({ members, dns }: { members: MemberResult[]; dns: boolean }) {
  if (members.length === 0) return <p className="subtle cloudnet-members-empty">No running containers on this network yet. Containers that start on it are routed as they start.</p>;
  return (
    <ul className="cloudnet-members" aria-label="Containers on this network">
      {members.map((m) => {
        const ok = m.routed && (!dns || m.dns === true);
        return (
          <li key={m.name}>
            <Lamp spec={ok ? { tone: "ok", label: "Routed", icon: CircleCheck } : m.routed ? { tone: "warn", label: "Routed, DNS unchanged", icon: CircleDashed } : { tone: "danger", label: "Not routed", icon: CircleX }} hideLabel size={12} />
            <span className="mono">{m.name}</span>
            <span className="subtle">{ok ? (dns ? "Routed, private DNS" : "Routed") : (m.note ?? "Not routed")}</span>
          </li>
        );
      })}
    </ul>
  );
}

function LinkCard({ link, onEdit }: { link: LinkView; onEdit: () => void }) {
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  const { confirm } = useUi();
  const [busy, setBusy] = useState<null | "connect" | "disconnect" | "apply">(null);
  const [error, setError] = useState<string | null>(null);
  const status = link.status;
  const live = status.state !== "stopped";
  const refresh = () => void queryClient.invalidateQueries({ queryKey: [engine, "cloudnet"] });

  const act = async (what: "connect" | "disconnect" | "apply") => {
    setBusy(what);
    setError(null);
    try {
      if (what === "connect") {
        const outcome = await api.cloudLinkConnect(engine, link.id);
        const routed = outcome.members.filter((m) => m.routed).length;
        notify({ tone: "ok", title: `Started ${link.name}`, description: `${pluralize(routed, "container")} on ${link.network} routed through the gateway.` }, "success");
      } else if (what === "disconnect") {
        await api.cloudLinkDisconnect(engine, link.id);
        notify({ tone: "ok", title: `Disconnected ${link.name}` }, "success");
      } else {
        await api.cloudLinkApply(engine, link.id);
      }
    } catch (e) {
      setError((e as EngineErrorPayload).message);
    } finally {
      setBusy(null);
      refresh();
    }
  };

  return (
    <li className="cloudnet-link" aria-labelledby={`cloudnet-${link.id}`}>
      <div className="cloudnet-head">
        <div className="cloudnet-title">
          <h3 id={`cloudnet-${link.id}`}>{link.name}</h3>
          <Lamp spec={busy === "connect" ? linkLamp("starting") : linkLamp(status.state)} />
        </div>
        <div className="cloudnet-actions">
          {live ? (
            <Button size="sm" icon={Unplug} isPending={busy === "disconnect"} isDisabled={!!busy} onPress={() => void act("disconnect")}>
              Disconnect
            </Button>
          ) : (
            <Button size="sm" variant="primary" icon={Plug} isPending={busy === "connect"} isDisabled={!!busy} onPress={() => void act("connect")}>
              Connect
            </Button>
          )}
          <IconButton size="sm" icon={Pencil} label={`Edit ${link.name}`} tooltip="Edit" isDisabled={!!busy} onPress={onEdit} />
          <IconButton
            size="sm"
            icon={Trash}
            label={`Delete ${link.name}`}
            tooltip="Delete"
            isDisabled={!!busy}
            onPress={async () => {
              const ok = await confirm({
                title: `Delete ${link.name}?`,
                body: "Quayside removes its gateway, takes its routes out of the network's containers and deletes its keys from the credential store.",
                confirmLabel: "Delete",
              });
              if (!ok) return;
              try {
                await api.cloudLinkDelete(engine, link.id);
              } catch (e) {
                setError((e as EngineErrorPayload).message);
              }
              refresh();
            }}
          />
        </div>
      </div>
      <p className="cloudnet-route">
        <span className="mono">{link.network}</span> to <span className="mono">{link.remoteCidrs.join(", ")}</span> over {link.protocol === "wireguard" ? "WireGuard" : "IPsec"} via{" "}
        <span className="mono">{link.endpoint}</span>
      </p>
      {busy === "connect" && <p className="subtle">Starting the gateway. The first time, it downloads WireGuard or strongSwan, which takes a minute.</p>}
      {error && (
        <Banner tone="danger" icon={TriangleExclamationPoint} title="That didn't work">
          {error}
        </Banner>
      )}
      {!busy && status.message && (status.state === "failed" || status.state === "connecting" || status.state === "stopped") && <p className={status.state === "failed" ? "flow-error" : "subtle"}>{status.message}</p>}
      {link.publicKey && (
        <div className="cloudnet-key">
          <span className="field-label">This side's public key</span>
          <div className="deploy-cmd">
            <code className="deploy-code mono" translate="no">
              {link.publicKey}
            </code>
            <CopyButton value={link.publicKey} label="Copy public key" />
          </div>
        </div>
      )}
      {live && (
        <dl className="cloudnet-facts">
          {status.gatewayIp && (
            <div>
              <dt>Gateway</dt>
              <dd className="mono">{status.gatewayIp}</dd>
            </div>
          )}
          {status.handshakeSecsAgo != null && (
            <div>
              <dt>Last handshake</dt>
              <dd>{status.handshakeSecsAgo < 5 ? "just now" : `${status.handshakeSecsAgo} seconds ago`}</dd>
            </div>
          )}
          {(status.rxBytes != null || status.txBytes != null) && (
            <div>
              <dt>Received, sent</dt>
              <dd>
                {formatBytes(status.rxBytes ?? 0)}, {formatBytes(status.txBytes ?? 0)}
              </dd>
            </div>
          )}
          {link.dnsDomains.length > 0 && (
            <div>
              <dt>Private DNS</dt>
              <dd className="mono">{link.dnsDomains.join(", ")}</dd>
            </div>
          )}
        </dl>
      )}
      {live && (
        <div className="cloudnet-routed">
          <div className="cloudnet-routed-head">
            <h4>Containers</h4>
            <Button size="sm" variant="quiet" icon={RefreshCw} isPending={busy === "apply"} isDisabled={!!busy} onPress={() => void act("apply")}>
              Route Again
            </Button>
          </div>
          <Members members={link.members} dns={link.dnsDomains.length > 0} />
        </div>
      )}
    </li>
  );
}

/** Site-to-site links from a container network to a private network in a cloud (`src-tauri/src/cloudnet`). */
export function CloudNetworks() {
  const engine = useActiveKind();
  const cloud = useQuery({ queryKey: [engine, "cloudnet"], queryFn: () => api.cloudNetworks(engine), refetchInterval: (q) => (q.state.data?.links.some((l) => l.status.state === "starting" || l.status.state === "connecting") ? 3000 : 15_000) });
  const [editing, setEditing] = useState<LinkView | null>(null);
  const [open, setOpen] = useState(false);
  const unsupported = cloud.data?.support === "unsupported" ? cloud.data.reason : null;
  const links = cloud.data?.links ?? [];

  return (
    <section className="deploy-card cloudnet" aria-labelledby="cloudnet-heading">
      <div className="cloudnet-head">
        <h2 id="cloudnet-heading">
          <Cloud size={16} aria-hidden="true" /> Cloud networks
        </h2>
        <Button
          size="sm"
          icon={Plus}
          isDisabled={!!unsupported}
          onPress={() => {
            setEditing(null);
            setOpen(true);
          }}
        >
          Add Cloud Network…
        </Button>
      </div>
      <p className="deploy-lede">
        Reach private resources in Azure, AWS, Google Cloud or your own network from containers on {engineNames[engine]}. Quayside runs a WireGuard or IPsec gateway container on the network you pick
        and routes that network's containers through it, with private DNS if you want it.{" "}
        <Link className="cell-link deploy-link" onPress={() => void openUrl(GUIDE)}>
          Setup guides <ExternalLink size={12} aria-hidden="true" />
        </Link>
      </p>
      {unsupported && (
        <Banner tone="info" icon={TriangleExclamationPoint} title={`${engineNames[engine]} can't route through a gateway`}>
          {unsupported}
        </Banner>
      )}
      {cloud.isError && (
        <Banner tone="danger" icon={TriangleExclamationPoint} title="Couldn't read cloud networks">
          {(cloud.error as unknown as EngineErrorPayload).message}
        </Banner>
      )}
      {links.length > 0 ? (
        <ul className="cloudnet-links">
          {links.map((l) => (
            <LinkCard
              key={l.id}
              link={l}
              onEdit={() => {
                setEditing(l);
                setOpen(true);
              }}
            />
          ))}
        </ul>
      ) : (
        !unsupported && !cloud.isPending && <p className="subtle">No cloud networks yet. Set up the VPN on the cloud's side first; each guide lists what to create and what to copy here.</p>
      )}
      <LinkDialog editing={editing} isOpen={open} onClose={() => setOpen(false)} />
    </section>
  );
}
