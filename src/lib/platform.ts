import { onLanguageChange, t } from "./i18n";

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
// i18n-ignore: product names
export const osName = { windows: "Windows", macos: "macOS", linux: "Linux" }[platform];

const trayAreaText = () => t("platform.os.trayArea", { windows: "the notification area", macos: "the menu bar", other: "the system tray" }, { select: platform });
const credentialStoreText = () =>
  t("platform.os.credentialStore", { windows: "Windows Credential Manager", macos: "your Keychain", other: "your desktop's keyring (Secret Service)" }, { select: platform });

/** Where the tray icon lives, in the OS's own words and the window's language. */
export let trayArea = trayAreaText();

/** Where Quayside keeps keys and tokens (the keyring crate's store on each OS), in the window's language. */
export let credentialStore = credentialStoreText();

onLanguageChange(() => {
  trayArea = trayAreaText();
  credentialStore = credentialStoreText();
});

// i18n-ignore-start: key names, as shortcuts are written in code
const MAC_KEYS: Record<string, string> = { Ctrl: "⌘", Alt: "⌥", Shift: "⇧", Enter: "↩", Backspace: "⌫" };
/** Apple writes modifiers in this order, before the key. */
const MAC_ORDER = ["Alt", "Shift", "Ctrl"];
// i18n-ignore-end

/** A key as people read it in the window's language: Ctrl, or Strg in German. Letters, F keys and arrows are themselves. */
function keyName(key: string): string {
  switch (key) {
    case "Ctrl":
      return t("platform.keys.ctrl", "Ctrl");
    case "Alt":
      return t("platform.keys.alt", "Alt");
    case "Shift":
      return t("platform.keys.shift", "Shift");
    case "Enter":
      return t("platform.keys.enter", "Enter");
    case "Space":
      return t("platform.keys.space", "Space");
    case "Esc":
      return t("platform.keys.esc", "Esc");
    case "Backspace":
      return t("platform.keys.backspace", "Backspace");
    default:
      return key;
  }
}

/** Shortcut keys as this OS writes them: `["Ctrl", "Shift", "D"]` is `["⇧", "⌘", "D"]` on macOS, where Command does what Ctrl does. */
export function shortcutKeys(keys: string[], mac = isMac): string[] {
  if (!mac) return keys.map(keyName);
  const modifiers = MAC_ORDER.filter((k) => keys.includes(k));
  return [...modifiers, ...keys.filter((k) => !MAC_ORDER.includes(k))].map((k) => MAC_KEYS[k] ?? keyName(k));
}

/** `"Ctrl+Shift+D"` as this OS writes it: unchanged on Windows and Linux (apart from the language's key names), `"⇧⌘D"` on macOS. Other text passes through. */
export function shortcutText(text: string, mac = isMac): string {
  if (!/^(Ctrl|Alt|Shift)\+./.test(text)) return text;
  return mac ? shortcutKeys(text.split("+"), true).join("") : text.split("+").map(keyName).join("+");
}

/** An `aria-keyshortcuts` value, with Command for Control on macOS. */
export function ariaShortcut(value: string, mac = isMac): string {
  // i18n-ignore: a key's name for aria-keyshortcuts
  return mac ? value.replace(/\bControl\b/g, "Meta") : value;
}
