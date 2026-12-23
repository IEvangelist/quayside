import { describe, expect, it } from "vitest";
import type { ResetPreview } from "../lib/api";
import { deletedItems } from "../lib/reset";

const preview = (usage: ResetPreview["usage"], networks = 0): ResetPreview => ({ engine: "wslc", restart: null, reason: null, usage, networks });

describe("engine reset", () => {
  it("lists each kind of thing Delete Everything removes, with counts and sizes", () => {
    const items = deletedItems(
      preview(
        [
          { kind: "images", count: 12, active: 4, sizeBytes: 1_191_000_000, reclaimableBytes: 470_700_000 },
          { kind: "containers", count: 5, active: 2, sizeBytes: 94_210, reclaimableBytes: 94_210 },
          // WSL Containers doesn't report volume sizes.
          { kind: "volumes", count: 1, active: 0, sizeBytes: null, reclaimableBytes: null },
          { kind: "buildCache", count: 43, active: 0, sizeBytes: 78_280_000, reclaimableBytes: 337_600 },
        ],
        2,
      ),
    );
    expect(items).toEqual(["12 images (1.2 GB)", "5 containers, 2 of them running", "1 volume and its data", "The build cache (78.3 MB)", "2 networks you created"]);
  });

  it("leaves out what the engine doesn't hold", () => {
    const empty = preview([
      { kind: "images", count: 0, active: 0, sizeBytes: 0, reclaimableBytes: 0 },
      { kind: "containers", count: 0, active: 0, sizeBytes: 0, reclaimableBytes: 0 },
      { kind: "buildCache", count: 17, active: 0, sizeBytes: 0, reclaimableBytes: 0 },
    ]);
    expect(deletedItems(empty)).toEqual([]);
    expect(deletedItems(preview([{ kind: "containers", count: 3, active: 0, sizeBytes: null, reclaimableBytes: null }]))).toEqual(["3 containers"]);
  });
});
