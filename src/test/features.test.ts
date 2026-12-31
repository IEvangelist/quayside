import { describe, expect, it } from "vitest";
import { SAMPLE_FLAGS, policyView } from "../../demo/fixtures/features/w0-flags-policy";
import { managedProviders } from "../components/ai/AiSettings";
import { isOn, type Feature, type FeaturesView } from "../lib/features";
import { changeable, featureCommands, hiddenCount, labsFeatures, lockLabel } from "../lib/labsFeatures";
import { type PolicyView } from "../lib/policy";
import { mcpDefault, policyGroups, policyValue } from "../lib/policyView";
import { defaultPreferences, managedPreferences } from "../lib/preferences";

const rust = import.meta.glob<string>(["../../src-tauri/src/features.rs", "../../src-tauri/src/policy.rs"], { query: "?raw", import: "default", eager: true });
const source = (file: string) => Object.entries(rust).find(([path]) => path.endsWith(file))![1];

const flag = (over: Partial<Feature> = {}): Feature => ({
  id: "energy",
  title: "Energy estimates",
  summary: "Estimates power.",
  effects: [{ kind: "background", text: "Samples power" }],
  docs: "container-details#energy",
  restart: false,
  shipped: true,
  on: false,
  active: false,
  hidden: false,
  lock: null,
  available: true,
  reason: null,
  confirmed: false,
  ...over,
});
const view = (...features: Feature[]): FeaturesView => ({ features, environment: null });
const HKLM = "HKLM\\SOFTWARE\\Policies\\Quayside";

describe("Labs flags", () => {
  it("lists shipped flags the organization didn't hide, and counts the hidden ones", () => {
    const list = view(flag(), flag({ id: "local-models", shipped: false }), flag({ id: "usb-devices", hidden: true, lock: { by: "policy", rule: "hidden", source: HKLM } }));
    expect(labsFeatures(list).map((f) => f.id)).toEqual(["energy"]);
    expect(hiddenCount(list)).toBe(1);
    expect(labsFeatures(undefined)).toEqual([]);
  });

  it("reads what applies now, so a flag waiting on a restart stays off until then", () => {
    expect(isOn(view(flag({ on: true, active: true })), "energy")).toBe(true);
    expect(isOn(view(flag({ on: true, active: false, restart: true })), "energy")).toBe(false);
    expect(isOn(view(flag()), "local-domains")).toBe(false);
    expect(isOn(undefined, "energy")).toBe(false);
  });

  it("offers Turn On and Turn Off for flags Labs can change, and asks first the first time", () => {
    const list = view(
      flag(),
      flag({ id: "resource-saver", title: "Resource saver", on: true, active: true, confirmed: true }),
      flag({ id: "local-domains", title: "Local domains and HTTPS", confirmed: true }),
      flag({ id: "mcp-gateway", lock: { by: "policy", rule: "off", source: HKLM } }),
      flag({ id: "windows-containers", available: false, reason: "Windows only" }),
    );
    expect(featureCommands(list)).toEqual([
      { id: "energy", title: "Energy estimates", label: "Turn On Energy estimates", on: true, asks: true },
      { id: "resource-saver", title: "Resource saver", label: "Turn Off Resource saver", on: false, asks: false },
      { id: "local-domains", title: "Local domains and HTTPS", label: "Turn On Local domains and HTTPS", on: true, asks: false },
    ]);
    expect(changeable(flag({ available: false, on: true }))).toBe(true);
    expect(lockLabel({ by: "environment", value: "all" })).toBe("Turned on by QUAYSIDE_FEATURES");
    expect(lockLabel({ by: "policy", rule: "on", source: HKLM })).toBe("Set by your organization");
  });

  it("describes each sample flag in the demo the way features.rs does", () => {
    const rs = source("features.rs");
    for (const f of SAMPLE_FLAGS) {
      for (const text of [f.title, f.summary, f.docs, ...f.effects.map((e) => e.text)]) expect(rs, `${f.id}: ${text}`).toContain(`"${text}"`);
      expect(rs).toContain(`FeatureId::${f.id.replace(/(^|-)(\w)/g, (_, _dash, c: string) => c.toUpperCase())} => "${f.id}"`);
    }
  });
});

describe("Managed settings", () => {
  const policy = (settings: PolicyView["settings"]): PolicyView => ({ managed: true, sources: [], entries: [], settings, unknown: [], issues: [], readMs: 0 });

  it("can set or lock every preference the window keeps", () => {
    const list = source("policy.rs").match(/pub const SETTINGS: &\[&str\] = &\[([\s\S]*?)\];/)![1];
    const listed = [...list.matchAll(/"([^"]+)"/g)].map((m) => m[1]);
    expect(Object.keys(defaultPreferences).filter((key) => !listed.includes(key))).toEqual([]);
  });

  it("locks some preferences and starts new installs from others, as the preference's own type", () => {
    const managed = managedPreferences(
      policy([
        { key: "updateChannel", value: "stable", locked: true, source: HKLM },
        { key: "closeToTray", value: 0, locked: true, source: HKLM },
        { key: "logMaxLines", value: "250000", locked: false, source: "/etc/quayside/policy.json" },
        { key: "theme", value: "sepia", locked: true, source: HKLM },
        { key: "network.mode", value: "manual", locked: true, source: HKLM },
      ]),
    );
    expect(managed.locked).toEqual({ updateChannel: "stable", closeToTray: false });
    expect(managed.recommended).toEqual({ logMaxLines: 250_000 });
    expect(managed.sources).toEqual({ updateChannel: HKLM, closeToTray: HKLM, logMaxLines: "/etc/quayside/policy.json" });
    expect(managedPreferences(null)).toEqual({ locked: {}, recommended: {}, sources: {} });
  });

  it("shows each key as text, grouped the way the schema is", () => {
    expect(policyValue("stable")).toBe("stable");
    expect(policyValue(["mcr.microsoft.com", "ghcr.io"])).toBe("mcr.microsoft.com, ghcr.io");
    expect(policyValue({ value: "dark", locked: false })).toBe("dark, as a starting value");
    expect(policyValue({ value: true, locked: true })).toBe("true, locked");
    expect(policyValue(60)).toBe("60");
    expect(policyValue({ Authorization: "••••" })).toBe("Authorization: ••••");
    expect(policyValue({ "docker.io": ["https://mirror.contoso.com"] })).toBe("docker.io: https://mirror.contoso.com");
    const org = policyView(
      { updates: { channel: "stable" }, network: { mode: "manual" }, features: { energy: "off" }, mcp: { enabled: false, defaultPolicy: { kube: "readOnly" } }, reporting: { headers: { Authorization: "Bearer x" } } },
      HKLM,
    );
    expect(policyGroups(org.entries).map((g) => g.title)).toEqual(["Labs features", "Updates", "Network", "MCP server", "Reporting"]);
    expect(org.entries.find((e) => e.key === "reporting.headers")).toMatchObject({ value: { Authorization: "••••" }, secret: true });
    expect(org.settings).toEqual([{ key: "updateChannel", value: "stable", locked: true, source: HKLM }]);
    expect(mcpDefault(org, "kube")).toBe("readOnly");
    expect(mcpDefault(org, "engine")).toBeNull();
  });

  it("leaves only the AI providers the organization allows, or none when it turned AI off", () => {
    expect(managedProviders(null, "copilot")).toEqual({ note: null, disabled: undefined, lock: null });
    expect(managedProviders({ allowed: ["copilot", "local"], source: HKLM }, "copilot")).toEqual({
      note: "Your organization allows GitHub Copilot or Local Model here.",
      disabled: ["openAi"],
      lock: "Limited by your organization",
    });
    expect(managedProviders({ allowed: ["local"], source: HKLM }, "off").note).toBe("Your organization allows Local Model here.");
    expect(managedProviders({ allowed: [], source: HKLM }, "off")).toEqual({
      note: "Your organization turned off AI in Quayside.",
      disabled: ["copilot", "openAi", "local"],
      lock: "Set by your organization",
    });
  });
});
