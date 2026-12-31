import { afterEach, describe, expect, it } from "vitest";
import { clearExplanations, explanationsNow, recordExplanation } from "../lib/aiHistory";
import { fileType } from "../lib/fileTypes";
import { formatAge } from "../lib/formatAge";
import { onLanguageChange, switchLanguage } from "../lib/i18n";
import * as microvm from "../lib/microvm";
import { pullOf, pullTitle } from "../lib/models";
import * as platform from "../lib/platform";
import { accents } from "../lib/preferences";
import * as sandboxes from "../lib/sandboxes";
import { shortcutList } from "../lib/shortcuts";
import { contextShortcuts } from "../lib/contextShortcuts";

/** The pseudo-locale's shape: accented, longer, in brackets. */
const PSEUDO = /^\[.*[^\x20-\x7e].*\]$/;

afterEach(() => switchLanguage("en"));

describe("text from src/lib", () => {
  it("follows a language change without a reload, and reads as it did in English", async () => {
    const now = Date.UTC(2026, 11, 29) / 1000;
    const read = () => ({
      shortcut: shortcutList[0].label,
      store: platform.credentialStore,
      tray: platform.trayArea,
      group: contextShortcuts("/containers", "")[0].title,
      age: formatAge(now - 300, now * 1000),
      ageNow: formatAge(now, now * 1000),
      accent: accents[0].label,
      fileKind: fileType({ name: "logo.png", isDir: false, kind: "file", mode: "-rw-r--r--" }).label,
      picker: sandboxes.CHOOSE_PROJECT,
      job: microvm.MICROVM_JOB_TITLE,
    });
    const english = read();
    expect(english).toEqual({
      shortcut: "Open the command palette",
      store: "Windows Credential Manager",
      tray: "the notification area",
      group: "Lists",
      age: "5m",
      ageNow: "now",
      accent: "Pink Ink",
      fileKind: "PNG image",
      picker: "Choose the sandbox's project folder",
      job: "Download the microVM runtime",
    });

    await switchLanguage("pseudo");
    for (const [what, text] of Object.entries(read())) expect(text, what).toMatch(PSEUDO);
    // What a group is stays the same in every language, so it can key the group.
    expect(contextShortcuts("/containers/web", "?tab=logs").map((g) => g.id)).toEqual(["details", "logs", "text"]);

    await switchLanguage("en");
    expect(read()).toEqual(english);
  });

  it("writes key names in the window's language, and macOS's symbols as they are", async () => {
    await switchLanguage("pseudo");
    const [ctrl, shift, key] = platform.shortcutKeys(["Ctrl", "Shift", "D"], false);
    expect(ctrl).toMatch(PSEUDO);
    expect(shift).toMatch(PSEUDO);
    expect(key).toBe("D");
    expect(platform.shortcutText("Ctrl+B", false)).toMatch(/^\[.+\]\+B$/);
    expect(platform.shortcutKeys(["Ctrl", "Shift", "D"], true)).toEqual(["⇧", "⌘", "D"]);
    expect(platform.shortcutKeys(["Esc"], true)[0]).toMatch(PSEUDO);
    expect(platform.shortcutText("Containers", false)).toBe("Containers");
  });

  it("tells a module when the language changes, and not while one loads or fails", async () => {
    let calls = 0;
    const stop = onLanguageChange(() => calls++);
    await switchLanguage("pseudo");
    expect(calls).toBe(1);
    await switchLanguage("fr", { load: () => Promise.reject(new Error("the chunk is missing")) });
    expect(calls).toBe(1);
    await switchLanguage("en");
    expect(calls).toBe(2);
    stop();
    await switchLanguage("pseudo");
    expect(calls).toBe(2);
  });

  it("still finds a job that started before the language changed", async () => {
    const title = pullTitle("llama3.2", { name: "Ollama on this computer" });
    expect(title).toBe("Pull llama3.2 into Ollama on this computer");
    await switchLanguage("pseudo");
    expect(pullTitle("llama3.2", { name: "Ollama on this computer" })).toMatch(PSEUDO);
    expect(pullOf(title)).toEqual({ model: "llama3.2", server: "Ollama on this computer" });
    expect(pullOf("Pull llama3.2 into Ollama on this computer, by hand")).toBeNull();
  });

  it("keeps one answer to a question asked again in another language", () => {
    clearExplanations();
    const input = { assist: "container", engine: "docker", id: "abc", trouble: "stopped" } as const;
    const answer = { subject: "web", provider: "Ollama", model: "llama3.2", text: "It exited 3." };
    recordExplanation({ ...answer, title: "Explain Why It Stopped", input });
    recordExplanation({ ...answer, title: "[Éẋþļáîñ Ŵĥý Îţ Šţöþþéð ŏñé ţŵŏ ţĥŕéé]", input, text: "Exit code 3." });
    expect(explanationsNow().map((e) => e.text)).toEqual(["Exit code 3."]);
    recordExplanation({ ...answer, title: "Explain Why It's Unhealthy", input: { ...input, trouble: "unhealthy" } });
    expect(explanationsNow()).toHaveLength(2);
    clearExplanations();
  });
});
