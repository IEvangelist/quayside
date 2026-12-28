/**
 * Labs flags and managed settings (docs/specs/w0-flags-policy.md).
 *
 * `features_list` lists the flags each feature's fixture in this folder exports as `flags` once its
 * feature ships. `?flags=a,b` (or `?flags=all`) starts those flags on, as if turned on earlier.
 * `?policy=` picks one of the policies below by name (`org`, `org-labs` or `typo`), or takes a policy as
 * JSON. `../params.ts` reads both from the URL. The `w0-flags-policy-sample` scenario fills Labs with
 * sample flags, so flows and the accessibility audit cover a flag that's off, one that's on, one that
 * can't run here and one that's locked (with `?policy=org-labs`).
 */
import type { EngineErrorPayload } from "../../../src/lib/api";
import type { EffectKind, Feature, FeatureId, FeatureLock, FeaturesView } from "../../../src/lib/features";
import type { PolicyEntry, PolicySetting, PolicyView } from "../../../src/lib/policy";
import { allFlags, flagOn, flags, policy as policyParam, problem } from "../params";
import { internals, type Handler } from "../plumbing";
import { onLinux, onMac, scenario } from "../world";

/** A flag as a feature's fixture describes it, in the words of its entry in src-tauri/src/features.rs. */
export interface DemoFlag {
  id: FeatureId;
  title: string;
  summary: string;
  effects: { kind: EffectKind; text: string }[];
  docs: string;
  restart?: boolean;
  /** The OSes it runs on; every one when left out. */
  os?: ("windows" | "macos" | "linux")[];
  /** A policy key it needs, and what Labs says without it. */
  needsPolicy?: [key: string, reason: string];
}

export const scenarios = {
  "w0-flags-policy-sample": "Labs with sample flags: one off, one on, one for Windows only and one that needs a collector from the organization's policy",
};

/** Real flags, as features.rs words them, standing in until their features ship. */
export const SAMPLE_FLAGS: DemoFlag[] = [
  {
    id: "resource-saver",
    title: "Resource saver",
    summary: "Stops an engine after it sits idle and starts it again when a container, the Docker API or Quayside needs it.",
    effects: [
      { kind: "background", text: "Watches for idle engines in the background" },
      { kind: "changes", text: "Stops idle engines and starts them on demand" },
    ],
    docs: "engines#resource-saver",
  },
  {
    id: "local-domains",
    title: "Local domains and HTTPS",
    summary: "Opens containers at names such as web.shop.localhost over HTTPS, with a certificate authority that signs only .localhost names.",
    effects: [
      { kind: "listens", text: "Listens on 127.0.0.1 ports 80 and 443" },
      { kind: "installs", text: "Adds a local certificate authority you trust once" },
    ],
    docs: "local-domains",
  },
  {
    id: "windows-containers",
    title: "Windows containers",
    summary: "Runs Windows containers beside your Linux engine, with Docker's Windows engine as a service.",
    effects: [
      { kind: "installs", text: "Installs Docker's Windows engine as a service" },
      { kind: "admin", text: "Asks for administrator rights to install it" },
    ],
    docs: "engines#windows-containers",
    os: ["windows"],
  },
  {
    id: "org-reporting",
    title: "Organization reporting",
    summary: "Sends a summary of this Quayside to your organization's collector at the endpoint its policy names.",
    effects: [
      { kind: "sends", text: "Sends Quayside's version, engines and vulnerability totals to your organization" },
      { kind: "background", text: "Sends on the schedule your organization's policy sets" },
    ],
    docs: "managed-settings#organization-reporting",
    needsPolicy: ["reporting.endpoint", "Needs a collector from your organization's policy"],
  },
];

const sample = scenario === "w0-flags-policy-sample";

/** Every flag a fixture here exports, and the samples in the sample scenario. */
function shippedFlags(): DemoFlag[] {
  const modules = import.meta.glob<{ flags?: DemoFlag[] }>(["./*.ts", "!./w0-flags-policy.ts"], { eager: true });
  const exported = Object.values(modules).flatMap((m) => m.flags ?? []);
  return sample ? [...exported, ...SAMPLE_FLAGS.filter((s) => !exported.some((e) => e.id === s.id))] : exported;
}

// ───────────── Policies ─────────────

type Raw = Record<string, unknown>;

const HKLM = "HKLM\\SOFTWARE\\Policies\\Quayside";

/** Named policies for ?policy=: a typical organization's, the same with Labs features set, and one with mistakes in it. */
const ORG: Raw = {
  version: 1,
  settings: { closeToTray: { value: true, locked: true }, theme: { value: "system", locked: false } },
  updates: { channel: "stable", mode: "notify" },
  registries: { allow: ["mcr.microsoft.com", "ghcr.io/contoso", "*.azurecr.io"] },
  ai: { allowedProviders: ["copilot", "local"] },
  mcp: { defaultPolicy: { kube: "readOnly" } },
  reporting: { endpoint: "https://collector.contoso.com/v1/quayside", headers: { Authorization: "Bearer demo" }, interval: 60 },
};
const POLICIES: Record<string, { source: string; policy: Raw; unknown?: [string, string][]; issues?: [string, string][] }> = {
  org: { source: HKLM, policy: ORG },
  "org-labs": { source: HKLM, policy: { ...ORG, features: { "local-domains": "off", "mcp-gateway": "hidden" } } },
  typo: {
    source: HKLM,
    policy: { version: 1, updates: { mode: "notify" } },
    unknown: [["updates.chanel", "Quayside doesn't know this key."]],
    issues: [["features.energy", "Expected \"on\", \"off\" or \"hidden\"."]],
  },
  // Every flag that has shipped, so Labs is empty however many there are.
  "hide-labs": { source: HKLM, policy: { version: 1, features: Object.fromEntries(shippedFlags().map((f) => [f.id, "hidden"])) } },
};

const SETTING_ALIASES: [string, string][] = [
  ["updates.channel", "updateChannel"],
  ["updates.mode", "updateMode"],
];

/** The view policy_get returns for a policy, flattened to keys as policy.rs does, secrets masked. */
export function policyView(policy: Raw, source: string, unknown: [string, string][] = [], issues: [string, string][] = []): PolicyView {
  const entries: PolicyEntry[] = [];
  const add = (key: string, value: unknown, secret = false) => entries.push({ key, value, source, secret });
  for (const [section, body] of Object.entries(policy)) {
    if (section === "version" || !body || typeof body !== "object" || Array.isArray(body)) continue;
    for (const [key, value] of Object.entries(body as Raw)) {
      if (section === "settings") add(`settings.${key}`, value && typeof value === "object" ? value : { value, locked: true });
      else if (section === "mcp" && key === "defaultPolicy" && value && typeof value === "object") for (const [scope, level] of Object.entries(value)) add(`mcp.defaultPolicy.${scope}`, level);
      else if (key === "headers" && value && typeof value === "object") add(`${section}.${key}`, Object.fromEntries(Object.keys(value).map((h) => [h, "••••"])), true);
      else add(`${section}.${key}`, value);
    }
  }
  const settings: PolicySetting[] = entries
    .filter((e) => e.key.startsWith("settings."))
    .map((e) => {
      const { value, locked } = e.value as { value: unknown; locked?: boolean };
      return { key: e.key.slice("settings.".length), value, locked: locked ?? true, source };
    });
  for (const [alias, key] of SETTING_ALIASES) {
    const entry = entries.find((e) => e.key === alias);
    if (entry && !settings.some((s) => s.key === key)) settings.push({ key, value: entry.value, locked: true, source });
  }
  const issue = ([key, problem]: [string, string]) => ({ key, source, problem });
  return {
    managed: entries.length > 0,
    sources: [{ location: source, scope: "machine", keys: entries.length }],
    entries,
    settings,
    unknown: unknown.map(issue),
    issues: issues.map(issue),
    readMs: 0.3,
  };
}

const NO_POLICY: PolicyView = { managed: false, sources: [], entries: [], settings: [], unknown: [], issues: [], readMs: 0.1 };

function currentPolicy(): PolicyView {
  if (policyParam.value) return policyView(policyParam.value, HKLM);
  if (!policyParam.name) return NO_POLICY;
  const named = Object.hasOwn(POLICIES, policyParam.name) ? POLICIES[policyParam.name] : undefined;
  if (named) return policyView(named.policy, named.source, named.unknown, named.issues);
  problem(`?policy=${policyParam.name} names no policy; the demo has ${Object.keys(POLICIES).join(", ")}, or takes one as JSON.`);
  return NO_POLICY;
}

const policy = currentPolicy();

// ───────────── Flags ─────────────

const os = onMac ? "macos" : onLinux ? "linux" : "windows";
const OS_NAMES = { windows: "Windows", macos: "macOS", linux: "Linux" } as const;
const ruleOf = (id: FeatureId) => policy.entries.find((e) => e.key === `features.${id}`);
const chosen = new Set<FeatureId>(shippedFlags().map((f) => f.id).filter(flagOn));
const confirmed = new Set<FeatureId>(chosen);
// The sample scenario starts with Resource saver on, so Labs shows a flag of each kind.
if (sample && !allFlags && !flags.size) {
  chosen.add("resource-saver");
  confirmed.add("resource-saver");
}

function feature(flag: DemoFlag): Feature {
  const reason =
    flag.os && !flag.os.includes(os)
      ? `${flag.os.map((o) => OS_NAMES[o]).join(" and ")} only`
      : flag.needsPolicy && !policy.entries.some((e) => e.key === flag.needsPolicy![0])
        ? flag.needsPolicy[1]
        : null;
  const rule = ruleOf(flag.id);
  const value = rule?.value;
  const lock: FeatureLock | null = value === "on" || value === "off" || value === "hidden" ? { by: "policy", rule: value, source: rule!.source } : null;
  const on = (lock ? value === "on" : chosen.has(flag.id)) && !reason;
  return {
    id: flag.id,
    title: flag.title,
    summary: flag.summary,
    effects: flag.effects,
    docs: flag.docs,
    restart: flag.restart ?? false,
    shipped: true,
    on,
    active: on,
    hidden: value === "hidden",
    lock,
    available: !reason,
    reason,
    confirmed: confirmed.has(flag.id),
  };
}

function view(): FeaturesView {
  return { features: shippedFlags().map(feature), environment: null };
}

const invalid = (message: string): EngineErrorPayload => ({ code: "invalidInput", message, detail: null });

export const handlers: Record<string, Handler> = {
  features_list: () => view(),
  features_set: (a) => {
    const flag = shippedFlags().find((f) => f.id === a.id);
    if (!flag) return Promise.reject(invalid(`Quayside has no Labs feature named ${String(a.id)}.`));
    const current = feature(flag);
    if (current.lock) return Promise.reject(invalid(`Your organization manages ${flag.title}, so it can't be changed here.`));
    if (a.on && current.reason) return Promise.reject(invalid(`${flag.title} can't run here: ${current.reason}.`));
    if (a.on) {
      chosen.add(flag.id);
      confirmed.add(flag.id);
    } else chosen.delete(flag.id);
    const next = view();
    void internals().invoke("plugin:event|emit", { event: "features-changed", payload: next });
    return next;
  },
  policy_get: () => policy,
};
