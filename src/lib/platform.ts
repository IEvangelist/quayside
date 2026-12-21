/** The OS Quayside runs on, so the chrome and shortcut hints can match it. */
export type Platform = "windows" | "macos" | "linux";

/** WebView2 says "Windows NT", WKWebView "Macintosh", and WebKitGTK "Linux" or "X11". */
export function platformOf(userAgent: string): Platform {
  if (/Macintosh|Mac OS X/.test(userAgent)) return "macos";
  if (/Windows/.test(userAgent)) return "windows";
  return "linux";
}

/** The demo sets `data-platform` first to keep the Windows chrome it shows everywhere. Without a DOM (tests, prerendering) it's Windows too. */
export const platform: Platform =
  typeof document === "undefined" ? "windows" : (document.documentElement.dataset.platform as Platform | undefined) || platformOf(navigator.userAgent);

export const isMac = platform === "macos";

/** The OS's name for UI text: "Windows", "macOS" or "Linux". */
export const osName = { windows: "Windows", macos: "macOS", linux: "Linux" }[platform];

/** Where the tray icon lives, in the OS's own words. */
export const trayArea = { windows: "the notification area", macos: "the menu bar", linux: "the system tray" }[platform];

/** Where Quayside keeps keys and tokens (the keyring crate's store on each OS). */
export const credentialStore = { windows: "Windows Credential Manager", macos: "your Keychain", linux: "your desktop's keyring (Secret Service)" }[platform];

const MAC_KEYS: Record<string, string> = { Ctrl: "⌘", Alt: "⌥", Shift: "⇧", Enter: "↩", Backspace: "⌫" };
/** Apple writes modifiers in this order, before the key. */
const MAC_ORDER = ["Alt", "Shift", "Ctrl"];

/** Shortcut keys as this OS writes them: `["Ctrl", "Shift", "D"]` is `["⇧", "⌘", "D"]` on macOS, where Command does what Ctrl does. */
export function shortcutKeys(keys: string[], mac = isMac): string[] {
  if (!mac) return keys;
  const modifiers = MAC_ORDER.filter((k) => keys.includes(k));
  return [...modifiers, ...keys.filter((k) => !MAC_ORDER.includes(k))].map((k) => MAC_KEYS[k] ?? k);
}

/** `"Ctrl+Shift+D"` as this OS writes it: unchanged on Windows and Linux, `"⇧⌘D"` on macOS. Other text passes through. */
export function shortcutText(text: string, mac = isMac): string {
  return mac && /^(Ctrl|Alt|Shift)\+./.test(text) ? shortcutKeys(text.split("+"), true).join("") : text;
}

/** An `aria-keyshortcuts` value, with Command for Control on macOS. */
export function ariaShortcut(value: string, mac = isMac): string {
  return mac ? value.replace(/\bControl\b/g, "Meta") : value;
}
