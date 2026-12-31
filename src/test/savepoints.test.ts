import { describe, expect, it } from "vitest";
import { takenToast, triggerText } from "../lib/savePointBridge";
import { transferText, type SavePoint, type TakenEvent } from "../lib/savepoints";

const point = (volume: string, more: Partial<SavePoint> = {}): SavePoint => ({
  id: `quayside-sp-${volume}-20261221-162900`,
  engine: "wslc",
  volume,
  createdMs: 0,
  sizeBytes: 1_000_000,
  trigger: { kind: "applyChanges", app: "shop" },
  hold: "stopped",
  held: [],
  labels: {},
  xattrFiles: 0,
  tookMs: 900,
  ...more,
});

const event = (more: Partial<TakenEvent>): TakenEvent => ({ engine: "wslc", trigger: { kind: "applyChanges", app: "shop" }, group: null, taken: [], skipped: [], ...more });

describe("the toast for save points Quayside took on its own", () => {
  it("restores the whole group from a toast about several volumes", () => {
    const toast = takenToast(event({ group: "7d2f0c9a41b83e56", taken: [point("shop_pgdata"), point("shop_redis-data")] }));
    expect(toast).toEqual({
      tone: "ok",
      title: "Save points taken",
      description: "Of shop_pgdata and shop_redis-data, before Apply Changes to shop.",
      href: "/volumes/shop_pgdata?tab=savepoints&restore=7d2f0c9a41b83e56&group=1",
    });
  });

  it("restores the one save point it took, and says which volumes it skipped and why", () => {
    const toast = takenToast(
      event({
        trigger: { kind: "agent", app: "shop", client: "Claude Code" },
        taken: [point("shop_pgdata")],
        skipped: [{ volume: "media", reason: "media holds 4.2 GB, more than the 1.0 GB limit for automatic save points." }],
      }),
    );
    expect(toast?.href).toBe("/volumes/shop_pgdata?tab=savepoints&restore=quayside-sp-shop_pgdata-20261221-162900");
    expect(toast?.description).toBe("Of shop_pgdata, before Claude Code changed shop. media holds 4.2 GB, more than the 1.0 GB limit for automatic save points.");
  });

  it("warns, and points at Settings, when every volume was skipped", () => {
    const toast = takenToast(event({ skipped: [{ volume: "shop_pgdata", reason: "The engine's disk has 2.3 GB free." }] }));
    expect(toast).toMatchObject({ tone: "warn", title: "Save point skipped", href: "/settings?section=save-points" });
  });

  it("stays quiet when nothing used a volume", () => {
    expect(takenToast(event({}))).toBeNull();
  });

  it("says any other trigger as it reads mid-sentence, not as its row starts", () => {
    const taken = [point("shop_pgdata")];
    expect(takenToast(event({ trigger: { kind: "restore", from: "quayside-sp-shop_pgdata-1" }, taken }))?.description).toBe("Of shop_pgdata, what was there before a restore.");
    expect(takenToast(event({ trigger: { kind: "found" }, taken }))?.description).toBe("Of shop_pgdata, found on the engine.");
  });
});

describe("a transfer's progress line", () => {
  it("never reads more done than the whole", () => {
    expect(transferText({ step: "Reading shop_pgdata", doneBytes: 70_000_000, totalBytes: 61_300_000 })).toBe("Reading shop_pgdata · 61.3 MB of 61.3 MB");
  });

  it("shows only the step before any bytes move, and the bytes alone when the size isn't known", () => {
    expect(transferText({ step: "Measuring shop_pgdata", doneBytes: 0, totalBytes: null })).toBe("Measuring shop_pgdata");
    expect(transferText({ step: "Sending shop_pgdata to ghcr.io", doneBytes: 8_400_000, totalBytes: null })).toBe("Sending shop_pgdata to ghcr.io · 8.4 MB");
  });
});

describe("why a save point exists", () => {
  it("has its own words for the middle of a sentence, rather than a lowercased row", () => {
    expect(triggerText({ kind: "applyChanges", app: "Shop" })).toBe("Before Apply Changes to Shop");
    expect(triggerText({ kind: "applyChanges", app: "Shop" }, true)).toBe("before Apply Changes to Shop");
    expect(triggerText({ kind: "agent", app: "shop", client: "Claude Code" }, true)).toBe("before Claude Code changed shop");
    expect(triggerText({ kind: "import", from: "backup.tar" }, true)).toBe("what was there before an import");
    expect(triggerText({ kind: "manual" }, true)).toBe("taken by you");
  });
});
