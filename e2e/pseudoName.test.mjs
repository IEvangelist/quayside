import { describe, expect, it } from "vitest";
import { pseudo } from "../src/lib/pseudo";
import { hasTextParts, pseudoName } from "./lib/pseudoName.mjs";

describe("a step's name in the pseudo-locale", () => {
  it("finds a control by its English name, through the catalog or not", () => {
    const trace = pseudoName("Trace", true);
    expect([pseudo("Trace"), "Trace"].map((n) => trace.test(n))).toEqual([true, true]);
    expect([pseudo("Trace route"), pseudo("Retrace"), "Trace route"].map((n) => trace.test(n))).toEqual([false, false, false]);
    expect(pseudoName("take a save point").test(pseudo("Take a Save Point Now"))).toBe(true);
    expect(pseudoName("Remove web-1", true).test(pseudo("Remove {{name}}").replace("{{name}}", "web-1"))).toBe(true);
    // A message whose value is another message, such as the engine plate's name.
    const plate = pseudo("{{engine}} WSL Containers").replace("{{engine}}", pseudo("Engine"));
    expect([pseudoName(/^Engine/).test(plate), pseudoName("Engine", true).test(`[${pseudo("Engine")}]`)]).toEqual([true, true]);
    // A message that starts in a block element reads with a space after its bracket.
    expect(pseudoName("Crashed on worker", true).test(`[ ${pseudo("Crashed on worker").slice(1)}`)).toBe(true);
  });

  it("gives a regex name the same letters and keeps its escapes, classes and anchors", () => {
    expect(pseudoName(/^More, \d+ pages?$/).test(pseudo("More, {{count}} pages").replace("{{count}}", "3"))).toBe(true);
    expect(pseudoName(/^More, \d+ pages?$/).test(pseudo("More, {{count}} pages, hidden").replace("{{count}}", "3"))).toBe(false);
    expect(pseudoName(/To/).test(pseudo("To"))).toBe(true);
    expect(pseudoName(/^copy [a-z]+$/i).test(pseudo("Copy digest"))).toBe(true);
    expect(pseudoName(/(?<verb>Stop)\s\w+/).test(pseudo("Stop web"))).toBe(true);
    expect([pseudo("Stop all"), pseudo("Stopped")].map((n) => pseudoName(/\bStop\b/).test(n))).toEqual([true, false]);
  });

  it("splits a :has-text selector, so its English text matches the accented form too", () => {
    const [base, text] = hasTextParts('.choice:has-text("In place of Ubuntu-24.04")');
    expect(base).toBe(".choice");
    expect(pseudoName(text).test(pseudo("In place of {{name}}").replace("{{name}}", "Ubuntu-24.04"))).toBe(true);
    expect(hasTextParts('button:has-text("Say \\"hi\\"")')).toEqual(["button", 'Say "hi"']);
    expect(hasTextParts(".choice")).toBeNull();
  });
});
