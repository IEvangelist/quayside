import { describe, expect, it } from "vitest";
import { classify } from "./support.mjs";

describe("classify", () => {
  it("keeps every note when a cell has more than one", () => {
    expect(classify("Yes (CI) (its service, which your account may start)")).toMatchObject({ label: "Verified", status: "yes", note: "CI · its service, which your account may start" });
  });

  it("keeps parentheses inside a note", () => {
    expect(classify("Built (a (b) c)")).toMatchObject({ label: "Built", note: "a (b) c" });
  });

  it("shows a link as its text, so no address stretches the column", () => {
    expect(classify("Engine: No (no proxy setting, [microsoft/WSL#40981](https://github.com/microsoft/WSL/issues/40981)). New containers: Yes").label).toBe(
      "Engine: No (no proxy setting, microsoft/WSL#40981). New containers: Yes",
    );
  });

  it("shows a cell with text after its parentheses whole", () => {
    expect(classify("Docker Engine in a WSL distro: Yes (a distro the test made). Linux: doesn't rest (CI)")).toMatchObject({
      label: "Docker Engine in a WSL distro: Yes (a distro the test made). Linux: doesn't rest (CI)",
      note: "",
    });
  });
});
