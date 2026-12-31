import { useQuery, useQueryClient } from "@tanstack/react-query";
import { openUrl } from "@tauri-apps/plugin-opener";
import { ChevronDown, Circle, CircleCheck, CircleDashed, CircleX, Cloud, ExternalLink, LoaderCircle, Pencil, Plug, Plus, RefreshCw, Trash, TriangleExclamationPoint, Unplug } from "lucide-react";
import { useEffect, useState } from "react";
import { Button as AriaButton, Input, Label, Link, ListBox, ListBoxItem, Popover, Select, SelectValue, Text, TextField, type Key } from "react-aria-components";
import { CopyButton } from "./DetailLayout";
import { Lamp, type LampSpec } from "./status";
import { Banner, Button, IconButton, Segmented } from "./ui";
import { FormDialog } from "./pageControls";
import { api, engineNames, type EngineErrorPayload } from "../lib/api";
import { useActivity } from "../lib/activity";
import { PROVIDERS, splitList, type CloudProtocol, type CloudProvider, type LinkDraft, type LinkState, type LinkView, type MemberResult } from "../lib/cloudnet";
import { DOCS_URL } from "../lib/docs";
import { useActiveKind } from "../lib/engine";
import { formatBytes } from "../lib/format";
import { t, T, useT } from "../lib/i18n";
import { useNetworks } from "../lib/queries";
import { useUi } from "../lib/ui";

const GUIDE = `${DOCS_URL}cloud-networks`;

function linkLamp(state: LinkState): LampSpec {
  switch (state) {
    case "connected":
      return { tone: "ok", label: t("cloudNetworks.state.connected", "Connected"), icon: CircleCheck };
    case "connecting":
      return { tone: "warn", label: t("cloudNetworks.state.connecting", "Waiting for the far side"), icon: LoaderCircle, spin: true };
    case "starting":
      return { tone: "warn", label: t("cloudNetworks.state.starting", "Starting"), icon: LoaderCircle, spin: true };
    case "failed":
      return { tone: "danger", label: t("cloudNetworks.state.failed", "Failed"), icon: CircleX };
    default:
      return { tone: "idle", label: t("cloudNetworks.state.notConnected", "Not connected"), icon: Circle };
  }
}

const PROTOCOLS: { id: CloudProtocol; label: string }[] = [
  { id: "ipsec", label: "IPsec (IKEv2)" },
  { id: "wireguard", label: "WireGuard" },
];

/** Where to find each value in the provider's own console, shown under the fields. */
const hints = (): Record<CloudProvider, { endpoint: string; dns: string }> => ({
  azure: { endpoint: t("cloudNetworks.hint.azure.endpoint", "The public IP of your virtual network gateway."), dns: t("cloudNetworks.hint.azure.dns", "An Azure DNS Private Resolver inbound endpoint, for zones like privatelink.database.windows.net.") },
  aws: { endpoint: t("cloudNetworks.hint.aws.endpoint", "Tunnel 1's outside IP address from the Site-to-Site VPN connection."), dns: t("cloudNetworks.hint.aws.dns", "A Route 53 Resolver inbound endpoint, for your private hosted zones.") },
  gcp: { endpoint: t("cloudNetworks.hint.gcp.endpoint", "The Cloud VPN gateway interface's public IP."), dns: t("cloudNetworks.hint.gcp.dns", "An inbound DNS server policy address, for your private zones.") },
  selfHosted: { endpoint: t("cloudNetworks.hint.selfHosted.endpoint", "The host and port of your WireGuard peer, like vpn.example.com:51820."), dns: t("cloudNetworks.hint.selfHosted.dns", "A DNS server on the far network, for its private zones.") },
});

const emptyDraft = (): LinkDraft => ({ name: "", network: "", provider: "azure", protocol: "ipsec", endpoint: "", remoteCidrs: [], dnsServers: [], dnsDomains: [] });

function LinkDialog({ editing, isOpen, onClose }: { editing: LinkView | null; isOpen: boolean; onClose: () => void }) {
  const t = useT();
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
  const hint = hints()[draft.provider];
  const keepSecret = !!editing && editing.protocol === draft.protocol && (wireguard ? editing.hasPresharedKey : true);

  return (
    <FormDialog
      isOpen={isOpen}
      onOpenChange={(o) => !o && !pending && onClose()}
      title={editing ? t("cloudNetworks.dialog.title.edit", "Edit {{name}}", { name: editing.name }) : t("cloudNetworks.dialog.title.add", "Add a Cloud Network")}
      submitLabel={editing ? t("cloudNetworks.dialog.submit.save", "Save") : t("cloudNetworks.dialog.submit.add", "Add")}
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
          notify({ tone: "ok", title: editing ? t("cloudNetworks.dialog.toast.saved", "Saved {{name}}", { name: saved.name }) : t("cloudNetworks.dialog.toast.added", "Added {{name}}", { name: saved.name }), description: editing ? t("cloudNetworks.dialog.toast.reconnect", "Connect again to use the new settings.") : undefined }, "success");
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
        <Banner tone="danger" icon={TriangleExclamationPoint} title={t("cloudNetworks.dialog.error", "Couldn't save")}>
          {error.message}
        </Banner>
      )}
      <TextField className="field" value={draft.name} onChange={(name) => set({ name })} name="cloud-name" autoFocus isRequired>
        <Label className="field-label">{t("cloudNetworks.dialog.name.label", "Name")}</Label>
        <Input className="input" placeholder={t("cloudNetworks.dialog.name.placeholder", "Like Azure dev")} autoComplete="off" />
      </TextField>
      <div className="field">
        <span className="field-label" id="cloud-provider">
          {t("cloudNetworks.dialog.cloud.label", "Cloud")}
        </span>
        <Segmented<CloudProvider>
          label={t("cloudNetworks.dialog.cloud.label", "Cloud")}
          value={draft.provider}
          onChange={(provider) => set({ provider, protocol: PROVIDERS.find((p) => p.id === provider)!.protocol })}
          options={PROVIDERS.map((p) => ({ id: p.id, label: p.label }))}
        />
        <Link className="link cloudnet-guide" onPress={() => void openUrl(`${GUIDE}#${PROVIDERS.find((p) => p.id === draft.provider)!.guide}`)}>
          {t("cloudNetworks.dialog.guide", "Setup guide for {{cloud}}", { cloud: PROVIDERS.find((p) => p.id === draft.provider)!.label })} <ExternalLink size={12} aria-hidden="true" />
        </Link>
      </div>
      <div className="field">
        <span className="field-label">{t("cloudNetworks.dialog.protocol.label", "Protocol")}</span>
        <Segmented<CloudProtocol> label={t("cloudNetworks.dialog.protocol.label", "Protocol")} value={draft.protocol} onChange={(protocol) => set({ protocol })} options={PROTOCOLS} />
      </div>
      <Select className="field" selectedKey={draft.network || null} onSelectionChange={(k: Key | null) => set({ network: k == null ? "" : String(k) })} placeholder={t("cloudNetworks.dialog.network.placeholder", "Choose a network…")} isRequired>
        <Label className="field-label">{t("cloudNetworks.dialog.network.label", "Container network")}</Label>
        <AriaButton className="input select-trigger">
          <SelectValue>{({ selectedText, isPlaceholder }) => <span className={isPlaceholder ? "subtle" : undefined}>{isPlaceholder ? t("cloudNetworks.dialog.network.placeholder", "Choose a network…") : selectedText}</span>}</SelectValue>
          <ChevronDown size={14} aria-hidden="true" className="subtle" />
        </AriaButton>
        <Text slot="description" className="field-description">
          {t("cloudNetworks.dialog.network.description", "Every running container on it reaches the cloud through the gateway.")}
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
        <Label className="field-label">{wireguard ? t("cloudNetworks.dialog.endpoint.peerLabel", "Peer endpoint") : t("cloudNetworks.dialog.endpoint.gatewayLabel", "Cloud VPN gateway address")}</Label>
        <Input className="input mono" placeholder={wireguard ? "vpn.example.com:51820" : "20.10.30.40"} spellCheck={false} autoComplete="off" />
        <Text slot="description" className="field-description">
          {wireguard && draft.provider !== "selfHosted" ? t("cloudNetworks.dialog.endpoint.relayDescription", "The public address and port of the WireGuard relay VM in your cloud network.") : hint.endpoint}
        </Text>
      </TextField>
      <TextField className="field" value={ranges} onChange={setRanges} name="cloud-ranges" isRequired>
        <Label className="field-label">{t("cloudNetworks.dialog.ranges.label", "Cloud address ranges")}</Label>
        <Input className="input mono" placeholder="10.1.0.0/16, 10.2.0.0/24" spellCheck={false} autoComplete="off" />
        <Text slot="description" className="field-description">
          {t("cloudNetworks.dialog.ranges.description", "The private ranges to reach through the tunnel. Separate them with commas.")}
        </Text>
      </TextField>
      {wireguard ? (
        <>
          <TextField className="field" value={draft.tunnelAddress ?? ""} onChange={(tunnelAddress) => set({ tunnelAddress })} name="cloud-tunnel" isRequired>
            <Label className="field-label">{t("cloudNetworks.dialog.tunnel.label", "Tunnel address")}</Label>
            <Input className="input mono" placeholder="10.99.0.2/32" spellCheck={false} autoComplete="off" />
            <Text slot="description" className="field-description">
              {t("cloudNetworks.dialog.tunnel.description", "This side's address inside the tunnel, as the peer's AllowedIPs lists it.")}
            </Text>
          </TextField>
          <TextField className="field" value={draft.peerPublicKey ?? ""} onChange={(peerPublicKey) => set({ peerPublicKey })} name="cloud-peer-key" isRequired>
            <Label className="field-label">{t("cloudNetworks.dialog.peerKey.label", "Peer public key")}</Label>
            <Input className="input mono" placeholder={t("cloudNetworks.dialog.peerKey.placeholder", "44 characters ending in =")} spellCheck={false} autoComplete="off" />
          </TextField>
          <TextField className="field" value={secret} onChange={setSecret} name="cloud-preshared" type="password">
            <Label className="field-label">{t("cloudNetworks.dialog.presharedKey.label", "Preshared key")}</Label>
            <Input className="input mono" autoComplete="off" placeholder={keepSecret ? t("cloudNetworks.dialog.secret.kept", "Saved; leave blank to keep it") : t("cloudNetworks.dialog.secret.optional", "Optional")} />
            <Text slot="description" className="field-description">
              {t("cloudNetworks.dialog.presharedKey.description", "Quayside keeps it in your system's credential store. Quayside makes this side's key pair when you save, and shows the public key to give the peer.")}
            </Text>
          </TextField>
        </>
      ) : (
        <>
          <TextField className="field" value={draft.localId ?? ""} onChange={(localId) => set({ localId })} name="cloud-local-id" isRequired>
            <Label className="field-label">{t("cloudNetworks.dialog.localId.label", "This site's public IP")}</Label>
            <Input className="input mono" placeholder="203.0.113.7" spellCheck={false} autoComplete="off" />
            <Text slot="description" className="field-description">
              {/* i18n-ignore: a command, typed as it is. */}
              <T id="cloudNetworks.dialog.localId.description" message="The address the cloud sees for this PC, which you entered as the local or customer gateway. Find it with {{command}}." values={{ command: <span className="mono">curl ifconfig.me</span> }} />
            </Text>
          </TextField>
          <TextField className="field" value={draft.remoteId ?? ""} onChange={(remoteId) => set({ remoteId })} name="cloud-remote-id">
            <Label className="field-label">{t("cloudNetworks.dialog.remoteId.label", "Cloud gateway's ID")}</Label>
            <Input className="input mono" placeholder={t("cloudNetworks.dialog.remoteId.placeholder", "Optional; the gateway address when blank")} spellCheck={false} autoComplete="off" />
          </TextField>
          <TextField className="field" value={secret} onChange={setSecret} name="cloud-psk" type="password" isRequired={!keepSecret}>
            <Label className="field-label">{t("cloudNetworks.dialog.psk.label", "Shared key")}</Label>
            <Input className="input mono" autoComplete="off" placeholder={keepSecret ? t("cloudNetworks.dialog.secret.kept", "Saved; leave blank to keep it") : undefined} />
            <Text slot="description" className="field-description">
              {t("cloudNetworks.dialog.psk.description", "The preshared key on the cloud's VPN connection. Quayside keeps it in your system's credential store.")}
            </Text>
          </TextField>
        </>
      )}
      <TextField className="field" value={dnsServers} onChange={setDnsServers} name="cloud-dns">
        <Label className="field-label">{t("cloudNetworks.dialog.dnsServers.label", "Private DNS server")}</Label>
        <Input className="input mono" placeholder={t("cloudNetworks.dialog.dnsServers.placeholder", "Optional, like 10.1.0.4")} spellCheck={false} autoComplete="off" />
        <Text slot="description" className="field-description">
          {hint.dns}
        </Text>
      </TextField>
      <TextField className="field" value={dnsDomains} onChange={setDnsDomains} name="cloud-domains">
        <Label className="field-label">{t("cloudNetworks.dialog.dnsDomains.label", "Private DNS domains")}</Label>
        {/* i18n-ignore: example domain names, the same in every language. */}
        <Input className="input mono" placeholder="privatelink.database.windows.net, internal.example" spellCheck={false} autoComplete="off" />
        <Text slot="description" className="field-description">
          {t("cloudNetworks.dialog.dnsDomains.description", "Names in these domains go to the private DNS server. Every other name resolves as before.")}
        </Text>
      </TextField>
    </FormDialog>
  );
}

function Members({ members, dns }: { members: MemberResult[]; dns: boolean }) {
  const t = useT();
  if (members.length === 0) return <p className="subtle cloudnet-members-empty">{t("cloudNetworks.members.empty", "No running containers on this network yet. Containers that start on it are routed as they start.")}</p>;
  return (
    <ul className="cloudnet-members" aria-label={t("cloudNetworks.members.label", "Containers on this network")}>
      {members.map((m) => {
        const ok = m.routed && (!dns || m.dns === true);
        return (
          <li key={m.name}>
            <Lamp spec={ok ? { tone: "ok", label: t("cloudNetworks.members.routed", "Routed"), icon: CircleCheck } : m.routed ? { tone: "warn", label: t("cloudNetworks.members.dnsUnchanged", "Routed, DNS unchanged"), icon: CircleDashed } : { tone: "danger", label: t("cloudNetworks.members.notRouted", "Not routed"), icon: CircleX }} hideLabel size={12} />
            <span className="mono">{m.name}</span>
            <span className="subtle">{ok ? (dns ? t("cloudNetworks.members.privateDns", "Routed, private DNS") : t("cloudNetworks.members.routed", "Routed")) : (m.note ?? t("cloudNetworks.members.notRouted", "Not routed"))}</span>
          </li>
        );
      })}
    </ul>
  );
}

function LinkCard({ link, onEdit }: { link: LinkView; onEdit: () => void }) {
  const t = useT();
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
        notify({ tone: "ok", title: t("cloudNetworks.link.started", "Started {{name}}", { name: link.name }), description: t("cloudNetworks.link.routed", { one: "{{count}} container on {{network}} routed through the gateway.", other: "{{count}} containers on {{network}} routed through the gateway." }, { count: routed, network: link.network }) }, "success");
      } else if (what === "disconnect") {
        await api.cloudLinkDisconnect(engine, link.id);
        notify({ tone: "ok", title: t("cloudNetworks.link.disconnected", "Disconnected {{name}}", { name: link.name }) }, "success");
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
              {t("cloudNetworks.link.disconnect", "Disconnect")}
            </Button>
          ) : (
            <Button size="sm" variant="primary" icon={Plug} isPending={busy === "connect"} isDisabled={!!busy} onPress={() => void act("connect")}>
              {t("cloudNetworks.link.connect", "Connect")}
            </Button>
          )}
          <IconButton size="sm" icon={Pencil} label={t("cloudNetworks.link.edit.label", "Edit {{name}}", { name: link.name })} tooltip={t("cloudNetworks.link.edit.action", "Edit")} isDisabled={!!busy} onPress={onEdit} />
          <IconButton
            size="sm"
            icon={Trash}
            label={t("cloudNetworks.link.delete.label", "Delete {{name}}", { name: link.name })}
            tooltip={t("cloudNetworks.link.delete.action", "Delete")}
            isDisabled={!!busy}
            onPress={async () => {
              const ok = await confirm({
                title: t("cloudNetworks.link.delete.title", "Delete {{name}}?", { name: link.name }),
                body: t("cloudNetworks.link.delete.body", "Quayside removes its gateway, takes its routes out of the network's containers and deletes its keys from the credential store."),
                confirmLabel: t("cloudNetworks.link.delete.action", "Delete"),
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
        <T
          id="cloudNetworks.link.route"
          message="{{network}} to {{ranges}} over {{protocol}} via {{endpoint}}"
          values={{
            network: <span className="mono">{link.network}</span>,
            ranges: <span className="mono">{link.remoteCidrs.join(", ")}</span>,
            protocol: link.protocol === "wireguard" ? "WireGuard" : "IPsec",
            endpoint: <span className="mono">{link.endpoint}</span>,
          }}
        />
      </p>
      {busy === "connect" && <p className="subtle">{t("cloudNetworks.link.starting", "Starting the gateway. The first time, it downloads WireGuard or strongSwan, which takes a minute.")}</p>}
      {error && (
        <Banner tone="danger" icon={TriangleExclamationPoint} title={t("cloudNetworks.link.error", "That didn't work")}>
          {error}
        </Banner>
      )}
      {!busy && status.message && (status.state === "failed" || status.state === "connecting" || status.state === "stopped") && <p className={status.state === "failed" ? "flow-error" : "subtle"}>{status.message}</p>}
      {link.publicKey && (
        <div className="cloudnet-key">
          <span className="field-label">{t("cloudNetworks.link.publicKey.label", "This side's public key")}</span>
          <div className="deploy-cmd">
            <code className="deploy-code mono" translate="no">
              {link.publicKey}
            </code>
            <CopyButton value={link.publicKey} label={t("cloudNetworks.link.publicKey.copy", "Copy public key")} copied={t("cloudNetworks.link.publicKey.copied", "Copied public key")} />
          </div>
        </div>
      )}
      {live && (
        <dl className="cloudnet-facts">
          {status.gatewayIp && (
            <div>
              <dt>{t("cloudNetworks.link.gateway", "Gateway")}</dt>
              <dd className="mono">{status.gatewayIp}</dd>
            </div>
          )}
          {status.handshakeSecsAgo != null && (
            <div>
              <dt>{t("cloudNetworks.link.handshake.label", "Last handshake")}</dt>
              <dd>{status.handshakeSecsAgo < 5 ? t("cloudNetworks.link.handshake.now", "just now") : t("cloudNetworks.link.handshake.ago", { one: "{{count}} second ago", other: "{{count}} seconds ago" }, { count: status.handshakeSecsAgo })}</dd>
            </div>
          )}
          {(status.rxBytes != null || status.txBytes != null) && (
            <div>
              <dt>{t("cloudNetworks.link.traffic.label", "Received, sent")}</dt>
              <dd>{t("cloudNetworks.link.traffic.value", "{{received}}, {{sent}}", { received: formatBytes(status.rxBytes ?? 0), sent: formatBytes(status.txBytes ?? 0) })}</dd>
            </div>
          )}
          {link.dnsDomains.length > 0 && (
            <div>
              <dt>{t("cloudNetworks.link.dns", "Private DNS")}</dt>
              <dd className="mono">{link.dnsDomains.join(", ")}</dd>
            </div>
          )}
        </dl>
      )}
      {live && (
        <div className="cloudnet-routed">
          <div className="cloudnet-routed-head">
            <h4>{t("cloudNetworks.link.containers", "Containers")}</h4>
            <Button size="sm" variant="quiet" icon={RefreshCw} isPending={busy === "apply"} isDisabled={!!busy} onPress={() => void act("apply")}>
              {t("cloudNetworks.link.routeAgain", "Route Again")}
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
  const t = useT();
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
          <Cloud size={16} aria-hidden="true" /> {t("cloudNetworks.title", "Cloud networks")}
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
          {t("cloudNetworks.add", "Add Cloud Network…")}
        </Button>
      </div>
      <p className="deploy-lede">
        <T
          id="cloudNetworks.lede"
          message="Reach private resources in Azure, AWS, Google Cloud or your own network from containers on {{engine}}. Quayside runs a WireGuard or IPsec gateway container on the network you pick and routes that network's containers through it, with private DNS if you want it. {{#guides}}Setup guides{{/guides}}"
          values={{
            engine: engineNames[engine],
            guides: (text) => (
              <Link className="cell-link deploy-link" onPress={() => void openUrl(GUIDE)}>
                {text} <ExternalLink size={12} aria-hidden="true" />
              </Link>
            ),
          }}
        />
      </p>
      {unsupported && (
        <Banner tone="info" icon={TriangleExclamationPoint} title={t("cloudNetworks.unsupported", "{{engine}} can't route through a gateway", { engine: engineNames[engine] })}>
          {unsupported}
        </Banner>
      )}
      {cloud.isError && (
        <Banner tone="danger" icon={TriangleExclamationPoint} title={t("cloudNetworks.readError", "Couldn't read cloud networks")}>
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
        !unsupported && !cloud.isPending && <p className="subtle">{t("cloudNetworks.empty", "No cloud networks yet. Set up the VPN on the cloud's side first; each guide lists what to create and what to copy here.")}</p>
      )}
      <LinkDialog editing={editing} isOpen={open} onClose={() => setOpen(false)} />
    </section>
  );
}
