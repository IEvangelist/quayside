import { describe, expect, it } from "vitest";
import { classify, compatibility } from "../lib/compatibility";

describe("compatibility matrix", () => {
  it("reads every row of docs/compatibility.md with a cell per engine", () => {
    expect(compatibility.length).toBeGreaterThan(30);
    for (const row of compatibility) expect(Object.keys(row.cells)).toEqual(["wslc", "docker", "podman", "apple", "windows"]);
  });

  it("reads cells the way the website does", () => {
    expect(classify("Yes")).toEqual({ status: "yes", label: "Verified", note: "" });
    expect(classify("No (blocks)")).toEqual({ status: "no", label: "Not supported", note: "blocks" });
    expect(classify("Built (`wsl --update`)")).toMatchObject({ status: "built", note: "wsl --update" });
    expect(classify("Not run").status).toBe("unverified");
    expect(classify("Not yet")).toMatchObject({ status: "planned", label: "Planned" });
  });
});
