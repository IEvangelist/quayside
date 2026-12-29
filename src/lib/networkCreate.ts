import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { call, supportOf, type EngineInfo, type EngineKind, type Network } from "./api";
import { useActivity } from "./activity";
import { useActiveKind } from "./engine";
import { contains, end, formatBlock, holds, isPrivate, nth, overlaps, parseAddress, parseCidr, type Block, type Family } from "./cidr";
import { t } from "./i18n";

/**
 * Creating a network with options (src-tauri/src/subnets and engine/networks.rs): the driver,
 * subnet, gateway, IP range, IPv6, DNS servers (Podman), internal, attachable (Docker's overlay
 * networks) and labels. The dialog reads what's in use when it opens (`network_space`: the
 * engine's networks and this computer's routes, VPNs included) and checks fields against it as you
 * type; Suggest a Free Subnet asks the backend for the first private block nothing touches.
 */

export type NetworkDriver = "bridge" | "macvlan" | "ipvlan" | "overlay";

export interface NetworkLabel {
  key: string;
  value: string;
}

/** What `network_create` takes. Empty fields leave the choice to the engine. */
export interface NetworkSpec {
  name: string;
  driver: NetworkDriver;
  subnet: string | null;
  gateway: string | null;
  ipRange: string | null;
  ipv6: boolean;
  ipv6Subnet: string | null;
  dns: string[];
  internal: boolean;
  attachable: boolean;
  labels: NetworkLabel[];
  parent: string | null;
}

/** A subnet something here already uses: one of the engine's networks, or a route on this computer. */
export interface UsedRange {
  prefix: string;
  family: Family;
  source: "network" | "route";
  /** The network's name, or the interface the route goes through. */
  name: string;
  gateway: string | null;
  /** The VPN the route goes through, by product when Quayside knows it. */
  vpn: string | null;
}

/** An interface a macvlan or ipvlan network can sit on. */
export interface HostInterface {
  name: string;
  subnet: string;
  address: string | null;
  gateway: string | null;
  /** The default route goes out through it. */
  default: boolean;
}

export interface NetworkSpace {
  engine: EngineKind;
  used: UsedRange[];
  interfaces: HostInterface[];
  networks: number;
  routes: number;
  networksProblem: string | null;
  routesProblem: string | null;
  ms: number;
  readMs: number;
}

export interface SubnetSuggestion {
  subnet: string;
  family: Family;
  gateway: string | null;
  networks: number;
  routes: number;
  vpns: string[];
  /** The whole answer, reading included when `fresh`. */
  ms: number;
  fresh: boolean;
}

export const networkCreateApi = {
  create: (engine: EngineKind, spec: NetworkSpec) => call<string>("network_create", { engine, spec }),
  space: (engine: EngineKind) => call<NetworkSpace>("network_space", { engine }),
  suggest: (engine: EngineKind, family: Family, prefix: number | null) => call<SubnetSuggestion>("network_suggest_subnet", { engine, family, prefix }),
};

/** What's in use, read when the dialog opens. It sits under the network list's key, so whatever refreshes the list refreshes it. */
export function useNetworkSpace(enabled: boolean) {
  const engine = useActiveKind();
  return useQuery({ queryKey: [engine, "networks", "space"], queryFn: () => networkCreateApi.space(engine), enabled, staleTime: 5_000 });
}

export function useCreateNetwork() {
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  return useMutation({
    mutationFn: (spec: NetworkSpec) => networkCreateApi.create(engine, spec),
    onSuccess: (_, spec) =>
      notify(
        {
          tone: "ok",
          title: t("networkCreate.toast.created", "Created network {{name}}", { name: spec.name }),
          description: spec.subnet ?? undefined,
          action: { label: t("networkCreate.toast.open", "Open Network"), href: `/networks/${encodeURIComponent(spec.name)}` },
        },
        "success",
      ),
    onSettled: () => void queryClient.invalidateQueries({ queryKey: [engine, "networks"] }),
  });
}

// ───────────── The form ─────────────

export interface LabelRow extends NetworkLabel {
  id: number;
}

export interface NetworkForm {
  name: string;
  driver: NetworkDriver;
  subnet: string;
  gateway: string;
  ipRange: string;
  ipv6: boolean;
  ipv6Subnet: string;
  /** Servers separated by commas or spaces. */
  dns: string;
  internal: boolean;
  attachable: boolean;
  labels: LabelRow[];
  parent: string;
}

export const emptyForm = (): NetworkForm => ({
  name: "",
  driver: "bridge",
  subnet: "",
  gateway: "",
  ipRange: "",
  ipv6: false,
  ipv6Subnet: "",
  dns: "",
  internal: false,
  attachable: false,
  labels: [],
  parent: "",
});

export const dnsServers = (text: string) => text.split(/[\s,]+/).filter(Boolean);

const orNull = (text: string) => (text.trim() ? text.trim() : null);

/** The spec the form describes, with empty fields and label rows left out. */
export function specOf(form: NetworkForm, engine: EngineInfo | undefined): NetworkSpec {
  const lan = form.driver === "macvlan" || form.driver === "ipvlan";
  const ipv6 = form.ipv6 || !can(engine, "networks.create.ipv4Only").ok;
  const dualStack = can(engine, "networks.create.dualStack").ok;
  return {
    name: form.name.trim(),
    driver: form.driver,
    subnet: ipv6 && !dualStack ? null : orNull(form.subnet),
    gateway: ipv6 && !dualStack ? null : orNull(form.gateway),
    ipRange: ipv6 && !dualStack ? null : orNull(form.ipRange),
    ipv6,
    ipv6Subnet: ipv6 ? orNull(form.ipv6Subnet) : null,
    dns: dnsServers(form.dns),
    internal: form.internal,
    attachable: form.driver === "overlay" && form.attachable,
    labels: form.labels.filter((l) => l.key.trim() || l.value).map((l) => ({ key: l.key.trim(), value: l.value })),
    parent: lan ? orNull(form.parent) : null,
  };
}

// ───────────── What the engine can do ─────────────

export type Can = { ok: true } | { ok: false; reason: string };

/** A create option's support on the engine; one the engine doesn't report is taken as there. */
export function can(engine: EngineInfo | undefined, feature: string): Can {
  const c = supportOf(engine, feature);
  return c?.support === "unsupported" ? { ok: false, reason: c.reason } : { ok: true };
}

/** Whether this Docker Engine is in a Swarm: only then does it list overlay networks (its ingress). */
export const inSwarm = (networks: Network[] | undefined) => (networks ?? []).some((n) => n.driver === "overlay");

export function driverSupport(engine: EngineInfo | undefined, driver: NetworkDriver, networks: Network[] | undefined): Can {
  if (driver === "bridge") return { ok: true };
  const support = can(engine, `networks.create.${driver}`);
  if (!support.ok || driver !== "overlay" || inSwarm(networks)) return support;
  // i18n-ignore: a command people type
  return { ok: false, reason: t("networkCreate.driver.overlayNoSwarm", "Overlay networks span the computers in a Docker Swarm, and this Docker Engine isn't in one. {{command}} starts one.", { command: "docker swarm init" }) };
}

// ───────────── Checks as you type ─────────────

export type Field = "name" | "subnet" | "gateway" | "ipRange" | "ipv6Subnet" | "dns" | "parent";

export interface Issue {
  /** Errors stop Create; warnings and notes don't. */
  tone: "error" | "warning" | "note";
  text: string;
  /** A one-press fix: the fields to set and the button's words. */
  fix?: { label: string; set: Partial<NetworkForm> };
}

export interface Checked {
  fields: Partial<Record<Field, Issue>>;
  labels: Record<number, Issue>;
  /** Any error at all. */
  blocked: boolean;
}

export interface CheckContext {
  engine: EngineInfo | undefined;
  networks: Network[] | undefined;
  space: NetworkSpace | undefined;
  /** After Create was pressed once, empty required fields count too. */
  submitted: boolean;
}

const NAME = /^[a-zA-Z0-9][a-zA-Z0-9_.-]*$/;
const LABEL = /^[a-zA-Z0-9][a-zA-Z0-9._/-]*$/;
const IFACE = /^[a-zA-Z0-9][a-zA-Z0-9_.-]{0,14}$/;
/** Linux names Wi-Fi interfaces wl…: wlan0, wlp2s0, wlx00c0ca1a2b3c. */
const WIFI = /^wl/;
export const MAX_DNS = 3;

function usedBlocks(space: NetworkSpace | undefined) {
  return (space?.used ?? []).flatMap((u) => {
    const p = parseCidr(u.prefix);
    return p.ok ? [{ used: u, block: p.block }] : [];
  });
}

/** How a route reads in a sentence: "a route through Wi-Fi", or through a VPN. */
export const routeWords = (u: UsedRange) =>
  u.vpn === "VPN" ? t("networkCreate.route.vpn", "a route through a VPN ({{name}})", { name: u.name }) : t("networkCreate.route.through", "a route through {{name}}", { name: u.vpn || u.name });

/** Whether a subnet clashes with what's in use: a network is an error, a route a warning. */
function clash(block: Block, space: NetworkSpace | undefined, lan: boolean): Issue | null {
  const hits = usedBlocks(space).filter((u) => overlaps(u.block, block));
  const network = hits.find((h) => h.used.source === "network");
  if (network) return { tone: "error", text: t("networkCreate.subnet.inUse", "{{name}} already uses {{prefix}}. Choose another subnet, or use Suggest.", { name: network.used.name, prefix: network.used.prefix }) };
  const route = hits.find((h) => h.used.source === "route");
  if (route && !lan) {
    const u = route.used;
    const vpn = u.vpn === "VPN";
    const text = t(
      "networkCreate.subnet.overlapsRoute",
      {
        vpn: "Overlaps {{prefix}}, a route through a VPN ({{name}}). Containers on this network can't reach addresses in it.",
        other: "Overlaps {{prefix}}, a route through {{name}}. Containers on this network can't reach addresses in it.",
      },
      { select: vpn ? "vpn" : "route", prefix: u.prefix, name: vpn ? u.name : u.vpn || u.name },
    );
    return { tone: "warning", text };
  }
  return null;
}

function nameIssue(form: NetworkForm, ctx: CheckContext): Issue | null {
  const name = form.name.trim();
  if (!name) return ctx.submitted ? { tone: "error", text: t("networkCreate.name.missing", "Enter a network name.") } : null;
  if (!NAME.test(name)) return { tone: "error", text: t("networkCreate.name.invalid", "Start with a letter or number, then use letters, numbers, _ . or - only.") };
  if (name.length > 128) return { tone: "error", text: t("networkCreate.name.tooLong", "Use 128 characters or fewer.") };
  if (ctx.networks?.some((n) => n.name === name)) return { tone: "error", text: t("networkCreate.name.taken", "There's already a network named {{name}}.", { name }) };
  return null;
}

function subnetIssue(form: NetworkForm, ctx: CheckContext, block: Block | null): Issue | null {
  const text = form.subnet.trim();
  if (!text) return null;
  const parsed = parseCidr(text);
  if (!parsed.ok && parsed.error === "format") return { tone: "error", text: t("networkCreate.subnet.format", "Enter the subnet as an address and a prefix length, like {{example}}.", { example: "172.20.0.0/24" }) };
  if (parsed.block.family === "ipv6") {
    return { tone: "error", text: t("networkCreate.subnet.isIpv6", "That's an IPv6 subnet. Turn on IPv6 and enter it as the IPv6 subnet."), fix: { label: t("networkCreate.subnet.moveToIpv6", "Move to IPv6"), set: { subnet: "", ipv6: true, ipv6Subnet: text } } };
  }
  if (!parsed.ok) {
    const fixed = formatBlock(parsed.block);
    return { tone: "error", text: t("networkCreate.subnet.hostBits", "A subnet starts at its first address: use {{block}}.", { block: fixed }), fix: { label: t("networkCreate.fix.use", "Use {{value}}", { value: fixed }), set: { subnet: fixed } } };
  }
  if (!block) return null;
  if (block.len < 8 || block.len > 30) return { tone: "error", text: t("networkCreate.subnet.size", "Use a subnet from /8 to /30. A /24 has room for 253 containers.") };
  const lan = form.driver === "macvlan" || form.driver === "ipvlan";
  const clashing = clash(block, ctx.space, lan);
  if (clashing) return clashing;
  if (lan) {
    const parent = ctx.space?.interfaces.find((i) => i.name === form.parent.trim());
    const parentBlock = parent ? parseCidr(parent.subnet) : null;
    if (parent && parentBlock?.ok && !overlaps(parentBlock.block, block)) {
      return { tone: "warning", text: t("networkCreate.subnet.offParent", "{{parent}} is on {{subnet}}, so containers on this subnet won't reach the devices there.", { parent: parent.name, subnet: parent.subnet }) };
    }
    return null;
  }
  if (!isPrivate(block)) return { tone: "warning", text: t("networkCreate.subnet.notPrivate", "{{block}} isn't a private range, so containers on this network can't reach the internet addresses in it.", { block: formatBlock(block) }) };
  return null;
}

function gatewayIssue(form: NetworkForm, block: Block | null): Issue | null {
  const text = form.gateway.trim();
  if (!text) return null;
  if (!form.subnet.trim()) return { tone: "error", text: t("networkCreate.gateway.needsSubnet", "Set a subnet first: the gateway is an address inside it.") };
  const addr = parseAddress(text);
  if (!addr || addr.family !== "ipv4") return { tone: "error", text: t("networkCreate.gateway.format", "Enter the gateway as an IPv4 address, like {{example}}.", { example: "172.20.0.1" }) };
  if (!block) return null;
  const first = nth(block, 1n);
  if (!holds(block, "ipv4", addr.value)) return { tone: "error", text: t("networkCreate.gateway.outside", "The gateway has to be inside {{block}}.", { block: formatBlock(block) }), fix: first ? { label: t("networkCreate.fix.use", "Use {{value}}", { value: first }), set: { gateway: first } } : undefined };
  if (addr.value === block.start) {
    return { tone: "error", text: t("networkCreate.gateway.subnetAddress", "{{gateway}} is the subnet's own address. Use one after it, like {{first}}.", { gateway: text, first: first ?? text }), fix: first ? { label: t("networkCreate.fix.use", "Use {{value}}", { value: first }), set: { gateway: first } } : undefined };
  }
  if (addr.value === end(block)) return { tone: "error", text: t("networkCreate.gateway.broadcast", "{{gateway}} is the subnet's broadcast address. Use one before it.", { gateway: text }) };
  return null;
}

function rangeIssue(form: NetworkForm, block: Block | null): Issue | null {
  const text = form.ipRange.trim();
  if (!text) return null;
  if (!form.subnet.trim()) return { tone: "error", text: t("networkCreate.ipRange.needsSubnet", "Set a subnet first: the IP range is part of it.") };
  const parsed = parseCidr(text);
  if (!parsed.ok && parsed.error === "hostBits" && parsed.block.family === "ipv4") {
    const fixed = formatBlock(parsed.block);
    return { tone: "error", text: t("networkCreate.ipRange.hostBits", "An IP range starts at its first address: use {{block}}.", { block: fixed }), fix: { label: t("networkCreate.fix.use", "Use {{value}}", { value: fixed }), set: { ipRange: fixed } } };
  }
  if (!parsed.ok && parsed.error === "format") return { tone: "error", text: t("networkCreate.ipRange.format", "Enter the IP range as an address and a prefix length, like {{example}}.", { example: "172.20.0.128/25" }) };
  if (!parsed.ok || parsed.block.family !== "ipv4") return { tone: "error", text: t("networkCreate.ipRange.notIpv4", "Enter an IPv4 range, like {{example}}.", { example: "172.20.0.128/25" }) };
  if (block && !contains(block, parsed.block)) return { tone: "error", text: t("networkCreate.ipRange.outside", "The IP range has to be inside {{block}}.", { block: formatBlock(block) }) };
  return null;
}

function ipv6Issue(form: NetworkForm, ctx: CheckContext): Issue | null {
  const text = form.ipv6Subnet.trim();
  if (!text) {
    if (ctx.submitted && ctx.engine?.kind === "wslc") return { tone: "error", text: t("networkCreate.ipv6.required", "WSL Containers needs an IPv6 subnet for an IPv6 network. Enter one, or use Suggest.") };
    return null;
  }
  const parsed = parseCidr(text);
  if (!parsed.ok && parsed.error === "hostBits" && parsed.block.family === "ipv6") {
    const fixed = formatBlock(parsed.block);
    return { tone: "error", text: t("networkCreate.ipv6.hostBits", "An IPv6 subnet starts at its first address: use {{block}}.", { block: fixed }), fix: { label: t("networkCreate.fix.use", "Use {{value}}", { value: fixed }), set: { ipv6Subnet: fixed } } };
  }
  if (!parsed.ok && parsed.error === "format") return { tone: "error", text: t("networkCreate.ipv6.format", "Enter the IPv6 subnet as an address and a prefix length, like {{example}}.", { example: "fd00:1::/64" }) };
  if (!parsed.ok || parsed.block.family !== "ipv6") return { tone: "error", text: t("networkCreate.ipv6.isIpv4", "That's an IPv4 subnet. Enter it as the subnet."), fix: { label: t("networkCreate.ipv6.moveToSubnet", "Move to Subnet"), set: { ipv6Subnet: "", subnet: text } } };
  if (parsed.block.len < 32 || parsed.block.len > 124) return { tone: "error", text: t("networkCreate.ipv6.size", "Use an IPv6 subnet from /32 to /124. Most networks use a /64.") };
  return clash(parsed.block, ctx.space, false);
}

function dnsIssue(form: NetworkForm): Issue | null {
  const servers = dnsServers(form.dns);
  if (servers.length > MAX_DNS) return { tone: "error", text: t("networkCreate.dns.tooMany", "Containers use at most {{max}} DNS servers.", { max: MAX_DNS }) };
  const bad = servers.find((s) => !parseAddress(s));
  return bad ? { tone: "error", text: t("networkCreate.dns.notAddress", "{{server}} isn't an IP address. DNS servers are addresses, like {{example}}.", { server: bad, example: "1.1.1.1" }) } : null;
}

function parentIssue(form: NetworkForm, ctx: CheckContext): Issue | null {
  const name = form.parent.trim();
  if (!name) {
    const engine = ctx.engine?.displayName;
    return {
      tone: "note",
      text:
        engine != null
          ? t("networkCreate.parent.standIn", "With no parent interface, {{engine}} makes a stand-in one: containers reach each other but nothing outside.", { engine })
          : t("networkCreate.parent.standInAnyEngine", "With no parent interface, the engine makes a stand-in one: containers reach each other but nothing outside."),
    };
  }
  if (!IFACE.test(name)) return { tone: "error", text: t("networkCreate.parent.invalid", "Interface names are up to 15 letters, numbers, _ . or -, like {{example}}.", { example: "eth0" }) };
  const known = ctx.space?.interfaces ?? [];
  if (known.length && !known.some((i) => i.name === name)) return { tone: "warning", text: t("networkCreate.parent.unknown", "There's no network interface named {{name}} on this computer.", { name }) };
  if (form.driver === "macvlan" && WIFI.test(name)) {
    return {
      tone: "warning",
      text: t("networkCreate.parent.wifi", "{{name}} is Wi-Fi. Access points drop traffic from MAC addresses that didn't connect to them, and macvlan gives each container its own. IPvlan containers share {{name}}'s, so they work over Wi-Fi.", { name }),
      fix: can(ctx.engine, "networks.create.ipvlan").ok ? { label: t("networkCreate.parent.useIpvlan", "Use IPvlan"), set: { driver: "ipvlan" } } : undefined,
    };
  }
  return null;
}

function labelIssues(form: NetworkForm): Record<number, Issue> {
  const out: Record<number, Issue> = {};
  const seen = new Set<string>();
  for (const row of form.labels) {
    const key = row.key.trim();
    if (!key && !row.value) continue;
    if (!key) out[row.id] = { tone: "error", text: t("networkCreate.labels.noName", "Give every label a name.") };
    else if (key.length > 128 || !LABEL.test(key)) out[row.id] = { tone: "error", text: t("networkCreate.labels.invalidName", "{{key}} can't be a label name. Label names use letters, numbers, . _ / and -, starting with a letter or number.", { key }) };
    else if (row.value.length > 1024) out[row.id] = { tone: "error", text: t("networkCreate.labels.valueTooLong", "{{key}}'s value has to be one line of up to 1,024 characters.", { key }) };
    else if (seen.has(key)) out[row.id] = { tone: "error", text: t("networkCreate.labels.duplicate", "{{key}} is there twice. Give each label a name of its own.", { key }) };
    seen.add(key);
  }
  return out;
}

/** Every field's problem, warning or note, in the same words the backend uses when it refuses. */
export function check(form: NetworkForm, ctx: CheckContext): Checked {
  const fields: Partial<Record<Field, Issue>> = {};
  const set = (field: Field, issue: Issue | null) => {
    if (issue) fields[field] = issue;
  };
  const parsedSubnet = parseCidr(form.subnet);
  const block = parsedSubnet.ok && parsedSubnet.block.family === "ipv4" ? parsedSubnet.block : null;
  const ipv6 = form.ipv6 || !can(ctx.engine, "networks.create.ipv4Only").ok;
  const v4Fields = !(ipv6 && !can(ctx.engine, "networks.create.dualStack").ok);
  const lan = form.driver === "macvlan" || form.driver === "ipvlan";
  set("name", nameIssue(form, ctx));
  if (v4Fields) {
    set("subnet", subnetIssue(form, ctx, block));
    if (can(ctx.engine, "networks.create.gateway").ok) {
      set("gateway", gatewayIssue(form, block));
      set("ipRange", rangeIssue(form, block));
    }
  }
  if (ipv6) set("ipv6Subnet", ipv6Issue(form, ctx));
  if (can(ctx.engine, "networks.create.dns").ok) set("dns", dnsIssue(form));
  if (lan) set("parent", parentIssue(form, ctx));
  const labels = labelIssues(form);
  const blocked = Object.values(fields).some((i) => i?.tone === "error") || Object.keys(labels).length > 0;
  return { fields, labels, blocked };
}
