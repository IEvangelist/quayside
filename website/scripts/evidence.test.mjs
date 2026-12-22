import { describe, expect, it } from "vitest";
import { evidenceBlocks } from "./evidence.mjs";

const isTest = (name) => ["lifecycle", "labels_and_health"].includes(name);

describe("evidenceBlocks", () => {
  it("gives each engine its commands when every command in a clause starts with that engine's CLI", () => {
    const blocks = evidenceBlocks("`wslc version`, `wslc info --format json`; `docker version`; `podman --version`", isTest);
    expect(blocks).toEqual([
      { engine: "wslc", commands: ["wslc version", "wslc info --format json"], note: "" },
      { engine: "docker", commands: ["docker version"], note: "" },
      { engine: "podman", commands: ["podman --version"], note: "" },
    ]);
  });

  it("splits on engine prefixes and keeps prose as a note", () => {
    const blocks = evidenceBlocks("Podman: `machine start`, or `machine init --now`. Docker Engine: Start runs `systemctl start docker` as root", isTest);
    expect(blocks.map((b) => [b.engine, b.commands.length, !!b.note])).toEqual([
      ["podman", 2, false],
      ["docker", 0, true],
    ]);
    expect(blocks[1].note).toContain("<code>systemctl start docker</code>");
  });

  it("leaves live test names to their own cards", () => {
    expect(evidenceBlocks("`lifecycle`, `labels_and_health`", isTest)).toEqual([]);
  });

  it("keeps mixed or engine-less evidence as one note for every engine, with links pointing at the doc", () => {
    const blocks = evidenceBlocks("Rootless machines read 0; see [Podman machines](#podman-machines)", isTest);
    expect(blocks).toHaveLength(1);
    expect(blocks[0].engine).toBeNull();
    expect(blocks[0].note).toContain("docs/compatibility.md#podman-machines");
  });
});
