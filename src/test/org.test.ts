import { describe, expect, it } from "vitest";
import cases from "../../src-tauri/tests/fixtures/registry-allow/cases.json";
import { checkReference, INTUNE_NAME, isImageId, origin, POLICY_KEY, registryRefusal, type Allowlist } from "../lib/org";

const list = (patterns: string[]): Allowlist => ({ rules: [{ key: POLICY_KEY, source: "test", patterns, engines: [], invalid: [] }] });

describe("the window's copy of the registry rules", () => {
  // src-tauri/src/org/allow.rs checks the same cases, so the window and the backend agree.
  it("holds the cases the backend holds", () => {
    const allow = list(cases.patterns);
    for (const c of cases.cases as { reference: string; allowed: boolean; blockedAs?: string; origin?: string }[]) {
      const refusal = checkReference(allow, "docker", c.reference);
      expect(refusal === null, c.reference).toBe(c.allowed);
      if (c.blockedAs) {
        expect(refusal?.registry, c.reference).toBe(c.blockedAs);
        expect(refusal?.message).toBe(`Your organization doesn't allow images from ${c.blockedAs} (registries.allow).`);
      }
      if (c.origin) {
        const o = origin(c.reference);
        expect(o && `${o.registry}/${o.repository}`, c.reference).toBe(c.origin);
      }
    }
  });

  it("allows everything without a list and nothing with an empty one, except images already here", () => {
    expect(checkReference(null, "docker", "anything/at:all")).toBeNull();
    expect(checkReference({ rules: [] }, "docker", "redis")).toBeNull();
    expect(checkReference(list([]), "docker", "mcr.microsoft.com/dotnet/sdk:9.0")?.registry).toBe("mcr.microsoft.com");
    expect(isImageId("a".repeat(64))).toBe(true);
    expect(checkReference(list([]), "docker", "a".repeat(64))).toBeNull();
    expect(checkReference(list(["docker.io"]), "docker", "redis $(whoami)")?.message).toContain("can't tell which registry");
  });

  it("applies Windows' list to WSL Containers only, after the organization's own", () => {
    const both: Allowlist = { rules: [...list(["ghcr.io", "docker.io"]).rules, { key: INTUNE_NAME, source: "HKLM", patterns: ["mcr.microsoft.com", "ghcr.io"], engines: ["wslc"], invalid: [] }] };
    expect(checkReference(both, "docker", "redis")).toBeNull();
    expect(checkReference(both, "wslc", "redis")?.message).toBe("Windows doesn't allow WSL Containers to use images from docker.io (WSLContainerRegistryAllowlist).");
    expect(checkReference(both, "wslc", "quay.io/x/y")?.key).toBe(POLICY_KEY);
    expect(checkReference(both, "wslc", "ghcr.io/x/y")).toBeNull();
  });

  it("says a whole registry is out of reach only when no pattern covers any of it", () => {
    const allow = list(["mcr.microsoft.com", "ghcr.io/contoso"]);
    expect(registryRefusal(allow, "docker", "docker.io")?.message).toBe("Your organization doesn't allow images from docker.io (registries.allow).");
    expect(registryRefusal(allow, "docker", "index.docker.io")?.registry).toBe("docker.io");
    expect(registryRefusal(allow, "docker", "ghcr.io")).toBeNull();
    expect(registryRefusal(allow, "docker", "mcr.microsoft.com")).toBeNull();
  });
});
