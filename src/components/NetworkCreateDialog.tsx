import { Ban, Check, ChevronRight, CircleCheck, Info, Plus, Radar, TriangleExclamationPoint, X } from "lucide-react";
import { useEffect, useId, useMemo, useRef, useState, type ReactNode, type RefObject } from "react";
import {
  Button as AriaButton,
  Checkbox,
  Dialog,
  FieldError,
  Heading,
  Input,
  Label,
  Modal,
  ModalOverlay,
  Text,
  TextField,
  ToggleButton,
  ToggleButtonGroup,
} from "react-aria-components";
import type { EngineErrorPayload } from "../lib/api";
import { contains, formatBlock, overlaps, parseCidr, PRIVATE_V4, size, topRange, type Block, type Family } from "../lib/cidr";
import { useActiveKind, useEngine } from "../lib/engine";
import { T, t, useT } from "../lib/i18n";
import {
  can,
  check,
  driverSupport,
  emptyForm,
  networkCreateApi,
  routeWords,
  specOf,
  useCreateNetwork,
  useNetworkSpace,
  type Field,
  type Issue,
  type NetworkDriver,
  type NetworkForm,
  type NetworkSpace,
  type SubnetSuggestion,
  type UsedRange,
} from "../lib/networkCreate";
import { useNetworks } from "../lib/queries";
import { Banner, Button, DialogBody, IconButton } from "./ui";

// i18n-ignore-start: the drivers' own names, as the engines call them
const DRIVERS: { id: NetworkDriver; label: string }[] = [
  { id: "bridge", label: "Bridge" },
  { id: "macvlan", label: "Macvlan" },
  { id: "ipvlan", label: "IPvlan" },
  { id: "overlay", label: "Overlay" },
];
// i18n-ignore-end

/** What a driver makes, said under the choice. */
function driverAbout(driver: NetworkDriver): string {
  switch (driver) {
    case "bridge":
      return t("networkCreateDialog.driver.about.bridge", "A private network on the engine. Containers on it reach each other by name, and the internet through the engine.");
    case "macvlan":
      return t("networkCreateDialog.driver.about.macvlan", "Each container gets an address and a MAC address of its own on the parent interface's network, like another device plugged into it.");
    case "ipvlan":
      return t(
        "networkCreateDialog.driver.about.ipvlan",
        "Each container gets an address of its own on the parent interface's network and shares the interface's MAC address, for networks that allow one per port.",
      );
    case "overlay":
      return t("networkCreateDialog.driver.about.overlay", "Spans the computers in a Docker Swarm, for its services and, when it's attachable, for containers too.");
  }
}

/** `Macvlan`, `Macvlan and IPvlan`, `Macvlan, IPvlan and Overlay`. */
function words(items: string[]) {
  return items.length < 2 ? (items[0] ?? "") : t("networkCreateDialog.andList", "{{rest}} and {{last}}", { rest: items.slice(0, -1).join(", "), last: items[items.length - 1] });
}

const lanDriver = (d: NetworkDriver) => d === "macvlan" || d === "ipvlan";

/** A field's warning or note, said under it; errors go in the field's own error slot. */
function IssueText({ issue }: { issue: Issue }) {
  const Icon = issue.tone === "warning" ? TriangleExclamationPoint : Info;
  return (
    <span className="netc-issue" data-tone={issue.tone}>
      <Icon size={14} aria-hidden="true" />
      <span>{issue.text}</span>
    </span>
  );
}

function Fix({ issue, onFix }: { issue: Issue | undefined; onFix: (set: Partial<NetworkForm>) => void }) {
  if (!issue?.fix) return null;
  const { label, set } = issue.fix;
  return (
    <Button size="sm" variant="quiet" className="netc-fix" onPress={() => onFix(set)}>
      {label}
    </Button>
  );
}

function NetField({
  label,
  value,
  onChange,
  issue,
  description,
  placeholder,
  isDisabled,
  inputRef,
  autoFocus,
  name,
  after,
}: {
  label: string;
  value: string;
  onChange: (v: string) => void;
  issue?: Issue;
  description?: ReactNode;
  placeholder?: string;
  isDisabled?: boolean;
  inputRef?: RefObject<HTMLInputElement | null>;
  autoFocus?: boolean;
  name: string;
  /** Beside the input, such as Suggest. */
  after?: ReactNode;
}) {
  const error = issue?.tone === "error";
  // An error replaces the field's usual description rather than adding to it.
  const said = issue ? (error ? null : <IssueText issue={issue} />) : description;
  return (
    <TextField className="field" value={value} onChange={onChange} isInvalid={error} isDisabled={isDisabled} validationBehavior="aria" autoFocus={autoFocus} name={name}>
      <Label className="field-label">{label}</Label>
      <div className={after ? "netc-input-row" : undefined}>
        <Input ref={inputRef} className="input mono" placeholder={placeholder} spellCheck={false} autoComplete="off" />
        {after}
      </div>
      {said && (
        <Text slot="description" className="field-description">
          {said}
        </Text>
      )}
      <FieldError className="field-error">{error ? issue.text : null}</FieldError>
    </TextField>
  );
}

function CheckRow({ label, about, name, isSelected, isDisabled, onChange }: { label: string; about: ReactNode; name: string; isSelected: boolean; isDisabled?: boolean; onChange: (v: boolean) => void }) {
  return (
    <Checkbox className="checkbox" name={name} isSelected={isSelected} isDisabled={isDisabled} onChange={onChange}>
      {({ isSelected: on }) => (
        <>
          <span className="checkbox-box" aria-hidden="true">
            {on && <Check size={12} strokeWidth={3} />}
          </span>
          <span>
            {label}
            <span className="field-description netc-check-about">{about}</span>
          </span>
        </>
      )}
    </Checkbox>
  );
}

const timeWords = (ms: number) => (ms < 1 ? t("networkCreateDialog.time.underMs", "under a millisecond") : ms < 1000 ? `${Math.round(ms)} ms` : `${(ms / 1000).toFixed(1)} s`);

function Found({ s }: { s: SubnetSuggestion }) {
  const t = useT();
  const subnet = <span className="mono">{s.subnet}</span>;
  const networks = t("networkCreateDialog.count.networks", { one: "{{count}} network", other: "{{count}} networks" }, { count: s.networks });
  const routes = t("networkCreateDialog.count.routes", { one: "{{count}} route", other: "{{count}} routes" }, { count: s.routes });
  const time = timeWords(s.ms);
  const vpns = words(s.vpns.map((v) => (v === "VPN" ? t("networkCreateDialog.found.aVpn", "a VPN's") : t("networkCreateDialog.found.namedVpn", "{{name}}'s", { name: v }))));
  return (
    <p className="netc-found">
      <CircleCheck size={14} aria-hidden="true" />
      <span>
        {s.vpns.length ? (
          <T
            id="networkCreateDialog.found.withVpns"
            message="Nothing here uses {{subnet}}: checked {{networks}} and {{routes}}, including {{vpns}}, in {{time}}."
            values={{ subnet, networks, routes, vpns, time }}
          />
        ) : (
          <T id="networkCreateDialog.found.text" message="Nothing here uses {{subnet}}: checked {{networks}} and {{routes}}, in {{time}}." values={{ subnet, networks, routes, time }} />
        )}
      </span>
    </p>
  );
}

/** The private range a strip shows: the one holding the subnet, else 172.16.0.0/12, where Suggest starts. */
function stripRange(subnet: Block | null): Block {
  return PRIVATE_V4.find((r) => subnet && overlaps(r, subnet)) ?? PRIVATE_V4[1];
}

type Cell = { block: Block; label: string; state: "free" | "network" | "route" | "vpn"; yours: boolean; who: string[] };

function cellsOf(range: Block, used: UsedRange[], subnet: Block | null): Cell[] {
  const len = range.len + 4;
  const step = size({ family: "ipv4", start: 0n, len });
  const blocks = used.flatMap((u) => {
    const p = parseCidr(u.prefix);
    return p.ok && p.block.family === "ipv4" ? [{ u, block: p.block }] : [];
  });
  // The octet that changes from cell to cell: the second for 10/8 and 172.16/12, the third for 192.168/16.
  const octet = range.len < 16 ? 16n : 8n;
  return Array.from({ length: 16 }, (_, i) => {
    const block: Block = { family: "ipv4", start: range.start + BigInt(i) * step, len };
    const hits = blocks.filter((b) => overlaps(b.block, block));
    const state = hits.some((h) => h.u.source === "network") ? "network" : hits.some((h) => h.u.vpn) ? "vpn" : hits.length ? "route" : "free";
    const who = hits.map((h) => `${h.u.prefix}: ${h.u.source === "network" ? h.u.name : routeWords(h.u)}`);
    return { block, label: String((block.start >> octet) & 0xffn), state, yours: !!subnet && overlaps(subnet, block), who };
  });
}

/** Sixteen slices of one private range, each marked by what uses it. The table below says it in words. */
function AddressStrip({ used, subnet }: { used: UsedRange[]; subnet: Block | null }) {
  const t = useT();
  const range = stripRange(subnet);
  const cells = cellsOf(range, used, subnet);
  return (
    <div className="netc-strip" aria-hidden="true">
      <div className="netc-strip-head">
        <span className="mono">{formatBlock(range)}</span>
        <span className="netc-legend">
          <span className="netc-key" data-state="network">
            {t("networkCreateDialog.strip.network", "Network")}
          </span>
          <span className="netc-key" data-state="route">
            {t("networkCreateDialog.strip.route", "Route")}
          </span>
          <span className="netc-key" data-state="vpn">
            {t("networkCreateDialog.vpn", "VPN")}
          </span>
          <span className="netc-key" data-state="free">
            {t("networkCreateDialog.strip.free", "Free")}
          </span>
          {subnet && (
            <span className="netc-key" data-yours>
              {t("networkCreateDialog.strip.yours", "This network")}
            </span>
          )}
        </span>
      </div>
      <div className="netc-cells">
        {cells.map((c) => (
          <span
            key={c.label}
            className="netc-cell"
            data-state={c.state}
            data-yours={c.yours || undefined}
            title={c.who.length ? `${formatBlock(c.block)}\n${c.who.join("\n")}` : t("networkCreateDialog.strip.freeCell", "{{block}}: free", { block: formatBlock(c.block) })}
          >
            <span className="netc-cell-label mono">{c.label}</span>
          </span>
        ))}
      </div>
    </div>
  );
}

function InUse({ space, isPending, error, subnet, engineName }: { space: NetworkSpace | undefined; isPending: boolean; error: EngineErrorPayload | null; subnet: Block | null; engineName: string }) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const panelId = useId();
  if (error) {
    return (
      <p className="field-warning">
        <TriangleExclamationPoint size={14} aria-hidden="true" />
        <span>{t("networkCreateDialog.inUse.readFailed", "Couldn't read what's in use, so Suggest reads it again when you press it: {{error}}", { error: error.message })}</span>
      </p>
    );
  }
  if (isPending || !space) return <p className="field-description netc-reading">{t("networkCreateDialog.inUse.reading", "Reading what's in use…")}</p>;
  const shown = space.used.filter((u) => {
    const p = parseCidr(u.prefix);
    return p.ok && ((p.block.family === "ipv4" && PRIVATE_V4.some((r) => contains(r, p.block))) || p.block.family === "ipv6" || (subnet !== null && overlaps(p.block, subnet)));
  });
  const vpns = space.used.some((u) => u.vpn);
  const named = new Set(space.used.filter((u) => u.source === "network").map((u) => u.name)).size;
  return (
    <div className="netc-inuse">
      <AriaButton className="netc-disclosure" aria-expanded={open} aria-controls={open ? panelId : undefined} onPress={() => setOpen((o) => !o)}>
        <ChevronRight size={14} className="netc-chevron" aria-hidden="true" />
        {t(
          "networkCreateDialog.inUse.summary",
          { vpns: "In use here: {{networks}} and {{routes}}, VPNs included", other: "In use here: {{networks}} and {{routes}}" },
          {
            select: vpns ? "vpns" : "none",
            networks: t("networkCreateDialog.count.networks", { one: "{{count}} network", other: "{{count}} networks" }, { count: named }),
            routes: t("networkCreateDialog.count.routes", { one: "{{count}} route", other: "{{count}} routes" }, { count: space.routes }),
          },
        )}
      </AriaButton>
      {space.networksProblem && (
        <p className="field-warning">
          <TriangleExclamationPoint size={14} aria-hidden="true" />
          <span>
            {t("networkCreateDialog.inUse.networksFailed", "Couldn't read the networks on {{engine}}, so Suggest only avoids this computer's routes: {{problem}}", {
              engine: engineName,
              problem: space.networksProblem,
            })}
          </span>
        </p>
      )}
      {space.routesProblem && (
        <p className="field-warning">
          <TriangleExclamationPoint size={14} aria-hidden="true" />
          <span>
            {t("networkCreateDialog.inUse.routesFailed", "Couldn't read this computer's routes, so Suggest only avoids the networks on {{engine}}: {{problem}}", {
              engine: engineName,
              problem: space.routesProblem,
            })}
          </span>
        </p>
      )}
      {open && (
        <div id={panelId} className="netc-inuse-panel">
          <AddressStrip used={space.used} subnet={subnet} />
          {shown.length ? (
            <table className="kv netc-used" aria-label={t("networkCreateDialog.inUse.table", "Subnets in use")}>
              <thead className="visually-hidden">
                <tr>
                  <th scope="col">{t("networkCreateDialog.inUse.subnet", "Subnet")}</th>
                  <th scope="col">{t("networkCreateDialog.inUse.usedBy", "Used by")}</th>
                </tr>
              </thead>
              <tbody>
                {shown.map((u) => (
                  <tr key={`${u.source}:${u.prefix}:${u.name}`}>
                    <th scope="row">
                      <span className="mono">{u.prefix}</span>
                    </th>
                    <td>
                      {u.source === "network" ? (
                        <T id="networkCreateDialog.inUse.network" message="Network {{name}}" values={{ name: <span className="mono">{u.name}</span> }} />
                      ) : (
                        <>
                          {u.gateway ? (
                            <T
                              id="networkCreateDialog.inUse.routeVia"
                              message="Route through {{name}} {{#subtle}}via {{gateway}}{{/subtle}}"
                              values={{ name: u.name, gateway: u.gateway, subtle: (text) => <span className="subtle">{text}</span> }}
                            />
                          ) : (
                            t("networkCreateDialog.inUse.route", "Route through {{name}}", { name: u.name })
                          )}
                          {u.vpn && (
                            <span className="tag" data-tone="warn">
                              {u.vpn === "VPN" ? t("networkCreateDialog.vpn", "VPN") : t("networkCreateDialog.namedVpn", "{{name}} VPN", { name: u.vpn })}
                            </span>
                          )}
                        </>
                      )}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          ) : (
            <p className="field-description">{t("networkCreateDialog.inUse.empty", "Nothing in the private ranges is in use.")}</p>
          )}
          <p className="subtle netc-read">{t("networkCreateDialog.inUse.readIn", "Read in {{time}}.", { time: timeWords(space.ms) })}</p>
        </div>
      )}
    </div>
  );
}

const ORDER: Field[] = ["name", "parent", "subnet", "gateway", "ipRange", "ipv6Subnet", "dns"];

/** Create a Network: the name, driver, addresses, IPv6, DNS servers, access and labels, checked as you type. */
export function NetworkCreateDialog({ isOpen, onClose }: { isOpen: boolean; onClose: () => void }) {
  const t = useT();
  const engine = useActiveKind();
  const { activeInfo } = useEngine();
  const networks = useNetworks();
  const space = useNetworkSpace(isOpen);
  const create = useCreateNetwork();
  const [form, setForm] = useState<NetworkForm>(emptyForm);
  const [submitted, setSubmitted] = useState(false);
  const [error, setError] = useState<EngineErrorPayload | null>(null);
  const [suggesting, setSuggesting] = useState<Family | null>(null);
  const [found, setFound] = useState<Record<Family, SubnetSuggestion | null>>({ ipv4: null, ipv6: null });
  const [suggestError, setSuggestError] = useState<Record<Family, string | null>>({ ipv4: null, ipv6: null });
  const nextLabel = useRef(1);
  const refs: Record<Field, RefObject<HTMLInputElement | null>> = {
    name: useRef<HTMLInputElement>(null),
    parent: useRef<HTMLInputElement>(null),
    subnet: useRef<HTMLInputElement>(null),
    gateway: useRef<HTMLInputElement>(null),
    ipRange: useRef<HTMLInputElement>(null),
    ipv6Subnet: useRef<HTMLInputElement>(null),
    dns: useRef<HTMLInputElement>(null),
  };
  const aboutId = useId();
  const whyId = useId();

  useEffect(() => {
    if (!isOpen) return;
    setForm(emptyForm());
    setSubmitted(false);
    setError(null);
    setFound({ ipv4: null, ipv6: null });
    setSuggestError({ ipv4: null, ipv6: null });
  }, [isOpen]);

  const update = (set: Partial<NetworkForm>) => setForm((f) => ({ ...f, ...set }));
  const engineName = activeInfo?.displayName ?? t("networkCreateDialog.engineFallback", "The engine");
  // t: each driver's reason it can't be used is in the window's language.
  const drivers = useMemo(() => Object.fromEntries(DRIVERS.map((d) => [d.id, driverSupport(activeInfo, d.id, networks.data)])) as Record<NetworkDriver, ReturnType<typeof driverSupport>>, [activeInfo, networks.data, t]);
  const gateways = can(activeInfo, "networks.create.gateway");
  const dualStack = can(activeInfo, "networks.create.dualStack");
  const ipv4Only = can(activeInfo, "networks.create.ipv4Only");
  const dns = can(activeInfo, "networks.create.dns");
  const attachable = can(activeInfo, "networks.create.attachable");
  const ipv6 = form.ipv6 || !ipv4Only.ok;
  const v4Locked = ipv6 && !dualStack.ok;
  const lan = lanDriver(form.driver);
  const checked = check(form, { engine: activeInfo, networks: networks.data, space: space.data, submitted });
  const parsed = parseCidr(form.subnet);
  const subnet = parsed.ok && parsed.block.family === "ipv4" ? parsed.block : null;
  const parent = space.data?.interfaces.find((i) => i.name === form.parent.trim());
  const unavailable = new Map<string, string[]>();
  for (const d of DRIVERS) {
    const s = drivers[d.id];
    if (!s.ok) unavailable.set(s.reason, [...(unavailable.get(s.reason) ?? []), d.label]);
  }

  const chooseDriver = (driver: NetworkDriver) => {
    const fallback = space.data?.interfaces.find((i) => i.default)?.name ?? space.data?.interfaces[0]?.name ?? "";
    update({ driver, ...(lanDriver(driver) && !form.parent.trim() ? { parent: fallback } : {}), ...(driver !== "overlay" ? { attachable: false } : {}) });
  };

  const suggest = async (family: Family) => {
    const typed = parseCidr(family === "ipv4" ? form.subnet : form.ipv6Subnet);
    const len = typed.ok || typed.error === "hostBits" ? (typed.block.family === family ? typed.block.len : null) : null;
    const fits = len !== null && (family === "ipv4" ? len >= 8 && len <= 30 : len >= 48 && len <= 124);
    setSuggesting(family);
    setSuggestError((e) => ({ ...e, [family]: null }));
    try {
      const result = await networkCreateApi.suggest(engine, family, fits ? len : null);
      setFound((f) => ({ ...f, [family]: result }));
      if (family === "ipv6") update({ ipv6Subnet: result.subnet });
      else {
        const next = parseCidr(result.subnet);
        const inside = (text: string, single: boolean) => {
          if (!next.ok || !text.trim()) return text;
          const inner = single ? parseCidr(`${text.trim()}/32`) : parseCidr(text);
          return inner.ok && contains(next.block, inner.block) ? text : "";
        };
        update({ subnet: result.subnet, gateway: inside(form.gateway, true), ipRange: inside(form.ipRange, false) });
      }
    } catch (e) {
      setSuggestError((s) => ({ ...s, [family]: (e as EngineErrorPayload).message }));
    } finally {
      setSuggesting(null);
    }
  };

  const useInterface = () => {
    if (!parent) return;
    const block = parseCidr(parent.subnet);
    const range = block.ok ? topRange(block.block) : null;
    update({ subnet: parent.subnet, gateway: parent.gateway ?? "", ipRange: range ? formatBlock(range) : "" });
  };

  const submit = async () => {
    setSubmitted(true);
    const now = check(form, { engine: activeInfo, networks: networks.data, space: space.data, submitted: true });
    if (now.blocked) {
      const first = ORDER.find((f) => now.fields[f]?.tone === "error");
      if (first) refs[first].current?.focus();
      return;
    }
    setError(null);
    try {
      await create.mutateAsync(specOf(form, activeInfo));
      onClose();
    } catch (e) {
      setError(e as EngineErrorPayload);
    }
  };

  const suggestButton = (family: Family, label: string, isDisabled?: boolean) => (
    <Button icon={Radar} isPending={suggesting === family} isDisabled={isDisabled || (suggesting !== null && suggesting !== family)} onPress={() => void suggest(family)}>
      {label}
    </Button>
  );

  const status = (family: Family, value: string) => {
    const result = found[family];
    if (suggestError[family]) {
      return (
        <p className="field-error netc-found" data-tone="error">
          {suggestError[family]}
        </p>
      );
    }
    return result && result.subnet === value.trim() ? <Found s={result} /> : null;
  };

  return (
    <ModalOverlay className="modal-overlay" isOpen={isOpen} onOpenChange={(open) => !open && !create.isPending && onClose()} isDismissable={!create.isPending}>
      <Modal className="modal modal-wide">
        <Dialog className="dialog">
          <form
            className="run-form netc-form"
            noValidate
            onSubmit={(event) => {
              event.preventDefault();
              void submit();
            }}
          >
            <div className="dialog-header">
              <Heading slot="title" className="dialog-title">
                {t("networkCreateDialog.title", "Create a Network")}
              </Heading>
              <p className="muted">{t("networkCreateDialog.on", "On {{engine}}", { engine: engineName })}</p>
            </div>

            <DialogBody>
            {error && (
              <Banner tone="danger" icon={TriangleExclamationPoint} title={t("networkCreateDialog.failed", "The network wasn't created")}>
                {error.message}
              </Banner>
            )}

            <NetField
              label={t("networkCreateDialog.name.label", "Name")}
              name="network-name"
              value={form.name}
              onChange={(name) => update({ name })}
              issue={checked.fields.name}
              // i18n-ignore: an example name
              placeholder="backend…"
              inputRef={refs.name}
              autoFocus
            />

            <fieldset className="run-section">
              <legend className="field-label">{t("networkCreateDialog.driver.label", "Driver")}</legend>
              <ToggleButtonGroup
                className="segmented"
                aria-label={t("networkCreateDialog.driver.label", "Driver")}
                aria-describedby={`${aboutId}${unavailable.size ? ` ${whyId}` : ""}`}
                selectionMode="single"
                disallowEmptySelection
                selectedKeys={[form.driver]}
                onSelectionChange={(keys) => {
                  const next = [...keys][0];
                  if (next) chooseDriver(String(next) as NetworkDriver);
                }}
              >
                {DRIVERS.map((d) => (
                  <ToggleButton key={d.id} id={d.id} className="segment" isDisabled={!drivers[d.id].ok}>
                    {d.label}
                  </ToggleButton>
                ))}
              </ToggleButtonGroup>
              <p id={aboutId} className="field-description">
                {driverAbout(form.driver)}
              </p>
              {unavailable.size > 0 && (
                <div id={whyId} className="netc-whys">
                  {[...unavailable].map(([reason, labels]) => (
                    <p key={reason} className="netc-why">
                      <Ban size={14} aria-hidden="true" />
                      <span>
                        {words(labels)}: {reason}
                      </span>
                    </p>
                  ))}
                </div>
              )}
            </fieldset>

            {lan && (
              <div className="run-section">
                <NetField
                  label={t("networkCreateDialog.parent.label", "Parent interface")}
                  name="network-parent"
                  value={form.parent}
                  onChange={(p) => update({ parent: p })}
                  issue={checked.fields.parent}
                  // i18n-ignore: an example interface's name
                  placeholder="eth0…"
                  inputRef={refs.parent}
                  description={
                    parent
                      ? parent.gateway
                        ? t("networkCreateDialog.parent.aboutRouter", "{{name}} is on {{subnet}}, with its router at {{gateway}}.", { name: parent.name, subnet: parent.subnet, gateway: parent.gateway })
                        : t("networkCreateDialog.parent.about", "{{name}} is on {{subnet}}.", { name: parent.name, subnet: parent.subnet })
                      : undefined
                  }
                />
                {parent && (
                  <Button size="sm" variant="quiet" onPress={useInterface}>
                    {t("networkCreateDialog.parent.use", "Use {{name}}'s Network", { name: parent.name })}
                  </Button>
                )}
                <Fix issue={checked.fields.parent} onFix={update} />
              </div>
            )}

            <fieldset className="run-section netc-addresses">
              <legend className="field-label">{t("networkCreateDialog.addresses", "Addresses")}</legend>
              <div className="netc-block">
                <NetField
                  label={t("networkCreateDialog.subnet.label", "Subnet")}
                  name="network-subnet"
                  value={form.subnet}
                  onChange={(s) => update({ subnet: s })}
                  issue={checked.fields.subnet}
                  isDisabled={v4Locked}
                  placeholder="172.20.0.0/24…"
                  inputRef={refs.subnet}
                  description={
                    !dualStack.ok && v4Locked
                      ? dualStack.reason
                      : lan
                        ? t("networkCreateDialog.subnet.parentHint", "The network your parent interface is on.")
                        : t("networkCreateDialog.leaveEmpty", "Leave it empty and {{engine}} picks one.", { engine: engineName })
                  }
                  after={!lan && suggestButton("ipv4", t("networkCreateDialog.subnet.suggest", "Suggest a Free Subnet"), v4Locked)}
                />
                <Fix issue={checked.fields.subnet} onFix={update} />
                <div className="netc-status" role="status">
                  {status("ipv4", form.subnet)}
                </div>
              </div>
              <InUse space={space.data} isPending={space.isPending} error={space.error} subnet={subnet} engineName={engineName} />
              <div className="run-row netc-pair">
                <NetField
                  label={t("networkCreateDialog.gateway.label", "Gateway")}
                  name="network-gateway"
                  value={form.gateway}
                  onChange={(g) => update({ gateway: g })}
                  issue={checked.fields.gateway}
                  isDisabled={!gateways.ok || v4Locked}
                  placeholder={t("networkCreateDialog.gateway.placeholder", "The subnet's first address…")}
                  inputRef={refs.gateway}
                />
                <NetField
                  label={t("networkCreateDialog.ipRange.label", "IP range")}
                  name="network-ip-range"
                  value={form.ipRange}
                  onChange={(r) => update({ ipRange: r })}
                  issue={checked.fields.ipRange}
                  isDisabled={!gateways.ok || v4Locked}
                  placeholder={t("networkCreateDialog.ipRange.placeholder", "The whole subnet…")}
                  inputRef={refs.ipRange}
                  description={lan && !checked.fields.ipRange ? t("networkCreateDialog.ipRange.hint", "Pick a range your router doesn't hand out, so no two devices get the same address.") : undefined}
                />
              </div>
              <Fix issue={checked.fields.gateway ?? checked.fields.ipRange} onFix={update} />
              {!gateways.ok && (
                <p className="netc-why">
                  <Ban size={14} aria-hidden="true" />
                  <span>{gateways.reason}</span>
                </p>
              )}
              <CheckRow
                // i18n-ignore: the protocol's name
                label="IPv6"
                name="network-ipv6"
                isSelected={ipv6}
                isDisabled={!ipv4Only.ok}
                onChange={(on) => update({ ipv6: on })}
                about={ipv4Only.ok ? t("networkCreateDialog.ipv6.about", "Containers get an IPv6 address as well as an IPv4 one.") : ipv4Only.reason}
              />
              {ipv6 && (
                <div className="netc-block">
                  <NetField
                    label={t("networkCreateDialog.ipv6.subnet", "IPv6 subnet")}
                    name="network-ipv6-subnet"
                    value={form.ipv6Subnet}
                    onChange={(s) => update({ ipv6Subnet: s })}
                    issue={checked.fields.ipv6Subnet}
                    // i18n-ignore: an example subnet
                    placeholder="fd00:1::/64…"
                    inputRef={refs.ipv6Subnet}
                    description={
                      activeInfo?.kind === "wslc"
                        ? t("networkCreateDialog.ipv6.wslc", "WSL Containers needs one for an IPv6 network.")
                        : t("networkCreateDialog.leaveEmpty", "Leave it empty and {{engine}} picks one.", { engine: engineName })
                    }
                    after={suggestButton("ipv6", t("networkCreateDialog.ipv6.suggest", "Suggest"))}
                  />
                  <Fix issue={checked.fields.ipv6Subnet} onFix={update} />
                  <div className="netc-status" role="status">
                    {status("ipv6", form.ipv6Subnet)}
                  </div>
                </div>
              )}
            </fieldset>

            <NetField
              label={t("networkCreateDialog.dns.label", "DNS servers")}
              name="network-dns"
              value={form.dns}
              onChange={(d) => update({ dns: d })}
              issue={checked.fields.dns}
              isDisabled={!dns.ok}
              placeholder={dns.ok ? "1.1.1.1, 9.9.9.9…" : undefined}
              inputRef={refs.dns}
              description={dns.ok ? t("networkCreateDialog.dns.hint", "Containers on this network ask these, up to 3. Leave it empty for the engine's own.") : dns.reason}
            />

            <fieldset className="run-section">
              <legend className="field-label">{t("networkCreateDialog.access.label", "Access")}</legend>
              <CheckRow
                label={t("networkCreateDialog.access.internal", "Internal only")}
                name="network-internal"
                isSelected={form.internal}
                onChange={(internal) => update({ internal })}
                about={t("networkCreateDialog.access.internalAbout", "Containers on this network can't reach the internet or this computer.")}
              />
              <CheckRow
                label={t("networkCreateDialog.access.attachable", "Attachable")}
                name="network-attachable"
                isSelected={form.attachable && form.driver === "overlay"}
                isDisabled={!attachable.ok || form.driver !== "overlay"}
                onChange={(on) => update({ attachable: on })}
                about={
                  !attachable.ok
                    ? attachable.reason
                    : form.driver === "overlay"
                      ? t("networkCreateDialog.access.attachableOverlay", "Containers can join it as well as Swarm services.")
                      : t("networkCreateDialog.access.attachableOther", "Only overlay networks need it. Containers can join the other kinds without it.")
                }
              />
            </fieldset>

            <fieldset className="run-section">
              <legend className="field-label">{t("networkCreateDialog.labels.label", "Labels")}</legend>
              {form.labels.map((row) => {
                const problem = checked.labels[row.id];
                const set = (patch: Partial<typeof row>) => update({ labels: form.labels.map((l) => (l.id === row.id ? { ...l, ...patch } : l)) });
                return (
                  <div key={row.id} className="run-row-wrap">
                    <div className="run-row run-row-env">
                      <Input
                        className="input mono"
                        aria-label={t("networkCreateDialog.labels.name", "Label name")}
                        // i18n-ignore: an example label key
                        placeholder="com.example.team…"
                        value={row.key}
                        onChange={(e) => set({ key: e.target.value })}
                        spellCheck={false}
                        aria-invalid={!!problem || undefined}
                      />
                      <span className="subtle" aria-hidden="true">
                        =
                      </span>
                      <Input
                        className="input mono"
                        aria-label={t("networkCreateDialog.labels.value", "Label value")}
                        placeholder={t("networkCreateDialog.labels.valuePlaceholder", "value…")}
                        value={row.value}
                        onChange={(e) => set({ value: e.target.value })}
                        spellCheck={false}
                        autoComplete="off"
                      />
                      <IconButton size="sm" label={t("networkCreateDialog.labels.remove", "Remove label")} icon={X} onPress={() => update({ labels: form.labels.filter((l) => l.id !== row.id) })} />
                    </div>
                    {problem && (
                      <p className="field-error" role="alert">
                        {problem.text}
                      </p>
                    )}
                  </div>
                );
              })}
              <Button size="sm" variant="quiet" icon={Plus} onPress={() => update({ labels: [...form.labels, { id: nextLabel.current++, key: "", value: "" }] })}>
                {t("networkCreateDialog.labels.add", "Add Label")}
              </Button>
            </fieldset>
            </DialogBody>

            <div className="dialog-actions">
              <Button onPress={onClose} isDisabled={create.isPending}>
                {t("networkCreateDialog.cancel", "Cancel")}
              </Button>
              <Button type="submit" variant="primary" isPending={create.isPending}>
                {t("networkCreateDialog.submit", "Create Network")}
              </Button>
            </div>
          </form>
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
