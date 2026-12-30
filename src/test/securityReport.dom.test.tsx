// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ScanReport } from "../lib/api";
import { defaultPreferences } from "../lib/preferences";

const report = vi.hoisted(() => ({ current: null as ScanReport | null }));
vi.mock("../lib/api", async (original) => {
  const real = await original<typeof import("../lib/api")>();
  return {
    ...real,
    api: {
      ...real.api,
      securityReport: () => Promise.resolve(report.current),
      securityScanners: () => Promise.resolve([{ kind: "trivy", path: "trivy", version: "0.77.0", managed: false }, { kind: "grype", path: "grype", version: "0.124.0", managed: false }]),
    },
  };
});
vi.mock("../lib/engine", () => ({ useActiveKind: () => "docker" }));
vi.mock("../lib/activity", async (original) => ({ ...(await original<typeof import("../lib/activity")>()), useActivity: () => ({ runTask: vi.fn() }), useJobs: <T,>(select: (jobs: never[]) => T) => select([]) }));
vi.mock("../lib/ui", () => ({ useUi: () => ({ confirm: vi.fn() }) }));
vi.mock("../lib/preferences", async (original) => ({ ...(await original<typeof import("../lib/preferences")>()), usePreferences: () => ({ preferences: defaultPreferences, update: vi.fn() }) }));
vi.mock("../lib/ai", async (original) => ({ ...(await original<typeof import("../lib/ai")>()), useAiOn: () => false }));

const { ImageSecurity, foundBy } = await import("../components/Security");

globalThis.ResizeObserver ??= class {
  observe() {}
  unobserve() {}
  disconnect() {}
} as unknown as typeof ResizeObserver;

const joined: ScanReport = {
  image: "alpine:3.20",
  imageId: "sha256:abc",
  engine: "docker",
  scanner: "trivy",
  scannerVersion: "0.77.0",
  scannedMs: Date.UTC(2026, 11, 20),
  summary: { critical: 0, high: 1, medium: 0, low: 0, unknown: 0, fixable: 1 },
  vulnerabilities: [
    {
      id: "CVE-2026-1",
      severity: "high",
      package: "musl",
      installed: "1.2.5-r3",
      fixed: "1.2.5-r4",
      title: null,
      url: null,
      ratings: [
        { scanner: "trivy", severity: "medium" },
        { scanner: "grype", severity: "high" },
      ],
    },
  ],
  scanners: [
    { kind: "trivy", version: "0.77.0", found: 1 },
    { kind: "grype", version: "0.124.0", found: 0, error: "Grype's report couldn't be read." },
  ],
};

function show(r: ScanReport) {
  report.current = r;
  return render(
    <QueryClientProvider client={new QueryClient()}>
      <ImageSecurity reference="alpine:3.20" imageId="sha256:abc" />
    </QueryClientProvider>,
  );
}

afterEach(cleanup);

describe("A report joined from several scanners", () => {
  it("says which scanners finished and warns about the one that didn't", async () => {
    show(joined);
    expect(await screen.findByText(/with Trivy 0\.77\.0$/)).toBeTruthy();
    expect(screen.getByText("Grype couldn't finish this scan")).toBeTruthy();
    expect(screen.getByText(/Grype's report couldn't be read\. The report shows what Trivy 0\.77\.0 found\./)).toBeTruthy();
  });

  it("names every scanner that finished", async () => {
    show({ ...joined, scanners: [joined.scanners[0], { kind: "grype", version: "0.124.0", found: 1 }] });
    expect(await screen.findByText(/with Trivy 0\.77\.0 and Grype 0\.124\.0$/)).toBeTruthy();
    expect(screen.queryByText(/couldn't finish/)).toBeNull();
  });

  it("shows each scanner's rating only when they disagree", () => {
    expect(foundBy(joined.vulnerabilities[0].ratings!)).toBe("Trivy Medium · Grype High");
    expect(foundBy([{ scanner: "trivy", severity: "low" }, { scanner: "grype", severity: "low" }])).toBe("Trivy · Grype");
  });
});
