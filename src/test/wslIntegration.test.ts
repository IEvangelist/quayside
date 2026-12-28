import { describe, expect, it } from "vitest";
import { ago, distroHint, distroLamp, type WslDistro } from "../lib/wslIntegration";

const NOW = Date.UTC(2026, 11, 21, 16, 30);

const distro = (over: Partial<WslDistro> = {}): WslDistro => ({
  name: "Ubuntu-24.04",
  default: true,
  version: 2,
  running: true,
  enabled: true,
  enabledAtMs: NOW - 86_400_000,
  start: "systemd",
  options: { currentContext: true, dockerHost: false, rootSocket: false },
  relay: { version: "0.1.0", running: true, answers: true, startedMs: NOW - 600_000, lastConnectionMs: NOW - 4 * 60_000, fastPath: false, interop: true, bridgeFound: true, lastLog: null },
  outdated: false,
  problem: null,
  changes: [],
  ...over,
});

const quayside = { engine: "WSL Containers", fastPath: null };

describe("WSL distros", () => {
  it("names each state with a word, not a color alone", () => {
    expect(distroLamp(distro()).label).toBe("On");
    expect(distroLamp(distro({ enabled: false })).label).toBe("Off");
    expect(distroLamp(distro({ running: false })).label).toBe("On, distro stopped");
    expect(distroLamp(distro({ start: "profile", relay: null })).label).toBe("On, waiting for a shell");
    expect(distroLamp(distro({ relay: null })).label).toBe("Relay stopped");
    expect(distroLamp(distro({ outdated: true })).tone).toBe("warn");
    expect(distroLamp(distro({ problem: "The relay didn't answer." })).tone).toBe("danger");
  });

  it("says where Docker in a distro goes, and when it was last used", () => {
    expect(distroHint(distro(), quayside, NOW)).toBe("WSL 2. Docker here reaches WSL Containers through Quayside. Last used 4 minutes ago.");
    expect(distroHint(distro({ enabled: false }), quayside, NOW)).toBe("WSL 2. Docker here doesn't reach Quayside.");
    expect(distroHint(distro({ running: false, start: "profile", relay: null }), quayside, NOW)).toBe("WSL 2. Docker here reaches WSL Containers through Quayside. The relay starts when a shell opens.");
    // The fast path is WSL 2's: /mnt/wsl is shared only between WSL 2 distros. A relay that can't
    // open the shared socket goes through Quayside, and says so.
    const fast = { engine: "Docker Engine", fastPath: "Ubuntu-24.04" };
    const direct = distro().relay!;
    expect(distroHint(distro({ relay: { ...direct, fastPath: true } }), fast, NOW)).toMatch(/reaches Ubuntu-24\.04's Docker Engine directly/);
    expect(distroHint(distro({ relay: null, running: false }), fast, NOW)).toMatch(/reaches Ubuntu-24\.04's Docker Engine directly/);
    expect(distroHint(distro(), fast, NOW)).toMatch(/^WSL 2\. Docker here reaches Docker Engine through Quayside\./);
    expect(distroHint(distro({ version: 1, relay: null }), fast, NOW)).toMatch(/^WSL 1\. Docker here reaches Docker Engine through Quayside\./);
    expect(distroHint(distro({ problem: "The relay didn't answer." }), quayside, NOW)).toBe("WSL 2. The relay didn't answer.");
  });

  it("counts time the way people say it", () => {
    expect(ago(NOW - 10_000, NOW)).toBe("just now");
    expect(ago(NOW - 60_000, NOW)).toBe("1 minute ago");
    expect(ago(NOW - 3 * 3_600_000, NOW)).toBe("3 hours ago");
    expect(ago(NOW - 2 * 86_400_000, NOW)).toBe("2 days ago");
    expect(ago(NOW + 60_000, NOW)).toBe("just now");
  });
});
