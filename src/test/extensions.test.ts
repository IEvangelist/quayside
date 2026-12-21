import { describe, expect, it } from "vitest";
import { dialogOptions, navigateTarget, permissionLines, type Extension } from "../lib/extensions";

describe("extensions", () => {
  it("sends desktopUI.navigate calls to Quayside's pages", () => {
    expect(navigateTarget("container", { id: "web 1", tab: "logs" })).toBe("/containers/web%201?tab=logs");
    expect(navigateTarget("image", { id: "redis", tag: "8" })).toBe("/images/redis%3A8");
    expect(navigateTarget("volume", { id: "data" })).toBe("/volumes/data");
    expect(navigateTarget("container", {})).toBeNull();
    expect(navigateTarget("builds", {})).toBeNull();
  });

  it("reads Electron's open-dialog options", () => {
    expect(dialogOptions({ properties: ["openDirectory", "multiSelections"], filters: [{ name: "All", extensions: ["*"] }, { name: "Archives", extensions: ["tar", "gz"] }] })).toEqual({
      title: undefined,
      defaultPath: undefined,
      directory: true,
      multiple: true,
      filters: [{ name: "Archives", extensions: ["tar", "gz"] }],
    });
  });

  it("says what a backend gets before it's installed", () => {
    const ext = { ui: { title: "P", src: "http://localhost:49000", external: true }, backend: { compose: "vm/compose.yaml", services: ["portainer"], socket: null, bridgePort: null } } as Extension;
    const lines = permissionLines({ images: ["portainer/portainer-docker-extension:2.45.6"], dockerSocket: true, privileged: false, ports: ["127.0.0.1:49000:9000"], hostAccess: ["portainer adds the capability SYS_ADMIN"], hostBinaries: [], needsDockerCli: false }, ext);
    expect(lines).toContain("Its UI comes from http://localhost:49000.");
    expect(lines).toContain("Its backend mounts the engine's Docker socket, so it can control every container.");
    expect(lines).toContain("Its backend publishes 127.0.0.1:49000:9000.");
    expect(lines).toContain("Its backend reaches the host: portainer adds the capability SYS_ADMIN.");
    expect(lines.some((l) => l.includes("privileged"))).toBe(false);
  });
});
