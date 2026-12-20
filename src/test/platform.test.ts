import { describe, expect, it } from "vitest";
import { validLocale } from "../lib/format";
import { ariaShortcut, platformOf, shortcutKeys, shortcutText } from "../lib/platform";

describe("platform", () => {
  it("tells the OS from each webview's user agent", () => {
    expect(platformOf("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0")).toBe("windows");
    expect(platformOf("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)")).toBe("macos");
    expect(platformOf("Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Safari/605.1.15")).toBe("linux");
  });

  it("writes shortcuts with Command glyphs on macOS only", () => {
    expect(shortcutKeys(["Ctrl", "Shift", "D"], true)).toEqual(["⇧", "⌘", "D"]);
    expect(shortcutKeys(["Ctrl", "Shift", "D"], false)).toEqual(["Ctrl", "Shift", "D"]);
    expect(shortcutText("Ctrl+Shift+F", true)).toBe("⇧⌘F");
    expect(shortcutText("Alt+←", true)).toBe("⌥←");
    expect(shortcutText("Ctrl+,", true)).toBe("⌘,");
    expect(shortcutText("Ctrl+K", false)).toBe("Ctrl+K");
    expect(shortcutText("Containers", true)).toBe("Containers");
    expect(ariaShortcut("Control+K", true)).toBe("Meta+K");
    expect(ariaShortcut("Control+K", false)).toBe("Control+K");
  });

  it("ignores a POSIX locale that Intl can't read", () => {
    expect(validLocale("C")).toBeUndefined();
    expect(validLocale("en-US")).toBe("en-US");
    expect(validLocale(undefined)).toBeUndefined();
  });
});
