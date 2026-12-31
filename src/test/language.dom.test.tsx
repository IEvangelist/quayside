// @vitest-environment jsdom
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import { installMocks } from "../../demo/fixtures/mock";
import { LanguagePicker, LanguageStatus, TitleBarLanguage } from "../components/LanguagePicker";
import { ariaLocale, LanguageProvider, prepareLanguage } from "../components/LanguageProvider";
import { currentLanguage, flatten, switchLanguage, T, useT } from "../lib/i18n";
import { SettingLocked } from "../lib/policyView";
import { managedPreferences, PREFERENCES_KEY, PreferencesProvider } from "../lib/preferences";

beforeAll(() => installMocks({ log: true }));

afterEach(async () => {
  cleanup();
  localStorage.clear();
  await act(() => switchLanguage("en"));
});

function Heading() {
  const t = useT();
  return <h1>{t("settings.title", "Settings")}</h1>;
}

function renderLanguage({ language, locked = false }: { language?: string; locked?: boolean } = {}) {
  localStorage.setItem(PREFERENCES_KEY, JSON.stringify(language ? { language } : {}));
  render(
    <PreferencesProvider>
      <LanguageProvider>
        <MemoryRouter initialEntries={["/settings?section=appearance"]}>
          <Heading />
          <SettingLocked.Provider value={locked}>
            <LanguagePicker />
          </SettingLocked.Provider>
          <LanguageStatus />
        </MemoryRouter>
      </LanguageProvider>
    </PreferencesProvider>,
  );
}

describe("Settings > Appearance > Language", () => {
  it("lists each machine-translated language in itself with how much is translated, without Labs, and switches to it", async () => {
    renderLanguage();
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: /Language/ }));
    for (const name of ["Deutsch", "Español", "Français", "日本語", "Português (Brasil)", "中文（简体）"]) {
      expect(screen.getByRole("option", { name: new RegExp(`^${name.replace(/[\\^$.*+?()[\]{}|]/g, "\\$&")}`) }).textContent).toMatch(/\d+% translated/);
    }
    expect(screen.getByRole("option", { name: /^Deutsch/ }).textContent).toContain("German");
    expect(screen.getByRole("option", { name: /^Pseudo-locale/ })).toBeTruthy();

    await user.click(screen.getByRole("option", { name: /^Deutsch/ }));
    await waitFor(() => expect(document.documentElement.lang).toBe("de"));
    expect(JSON.parse(localStorage.getItem(PREFERENCES_KEY)!).language).toBe("de");
    // The German catalog loads, and the page reads in German without a reload.
    await waitFor(() => expect(screen.getByRole("heading").textContent).toBe("Einstellungen"));
  });

  it("shows the pseudo-locale on everything that goes through the catalog", async () => {
    renderLanguage({ language: "pseudo" });
    await waitFor(() => expect(screen.getByRole("heading").textContent).toMatch(/^\[Šéţţîñĝš/));
    expect(document.documentElement.lang).toBe("en-XA");
    expect(screen.getByText(/^\[Ţéẋţ ƒŕöɱ Ǫûáýšîðé'š çáţáļöĝ/)).toBeTruthy();
  });

  it("can't be changed while the organization's policy sets it", () => {
    renderLanguage({ locked: true });
    expect(screen.getByRole("button", { name: /Language/ }).hasAttribute("disabled")).toBe(true);
    expect(managedPreferences({ managed: true, sources: [], entries: [], unknown: [], issues: [], readMs: 0, settings: [{ key: "language", value: "ja", locked: true, source: "HKLM" }] }).locked).toEqual({ language: "ja" });
    expect(managedPreferences({ managed: true, sources: [], entries: [], unknown: [], issues: [], readMs: 0, settings: [{ key: "language", value: "tlh", locked: true, source: "HKLM" }] }).locked).toEqual({});
  });

  it("says when a language couldn't load, stays in the one it shows, and tries again", async () => {
    renderLanguage();
    await act(() => switchLanguage("fr", { load: () => Promise.reject(new Error("the chunk is missing")) }));
    expect(screen.getByRole("alert").textContent).toBe("Couldn't load Français, so Quayside stays in English: the chunk is missing");
    expect(document.documentElement.lang).toBe("en");
    await userEvent.click(screen.getByRole("button", { name: "Try Again" }));
    await waitFor(() => expect(document.documentElement.lang).toBe("fr"));
    expect(screen.queryByRole("alert")).toBeNull();
  });
});

describe("the title bar's language button", () => {
  function renderButton(language?: string) {
    localStorage.setItem(PREFERENCES_KEY, JSON.stringify(language ? { language } : {}));
    render(
      <PreferencesProvider>
        <LanguageProvider>
          <TitleBarLanguage />
        </LanguageProvider>
      </PreferencesProvider>,
    );
  }

  it("shows the language's short code and switches it from the same list Settings has", async () => {
    renderButton("en");
    const user = userEvent.setup();
    const button = screen.getByRole("button", { name: /^EN, Language: English/ });
    expect(button.textContent).toBe("EN");
    await user.click(button);
    expect(screen.queryByRole("option", { name: /^Pseudo-locale/ })).toBeNull();
    await user.click(screen.getByRole("option", { name: /^Deutsch/ }));
    await waitFor(() => expect(document.documentElement.lang).toBe("de"));
    expect(JSON.parse(localStorage.getItem(PREFERENCES_KEY)!).language).toBe("de");
    await waitFor(() => expect(screen.getByRole("button", { name: /^DE, Language: Deutsch/ }).textContent).toBe("DE"));
  });
});

describe("<T>", () => {
  it("puts nodes in placeholders and hands the text of a section to its function", () => {
    render(
      <p data-testid="t">
        <T id="test.rich" message="Turn on {{#labs}}Preview languages{{/labs}} for {{who}}." values={{ labs: (text) => <a href="#/settings?section=labs">{text}</a>, who: <strong>you</strong> }} />
      </p>,
    );
    const p = screen.getByTestId("t");
    expect(p.textContent).toBe("Turn on Preview languages for you.");
    expect(p.querySelector("a")!.textContent).toBe("Preview languages");
    expect(p.querySelector("strong")!.textContent).toBe("you");
  });

  it("renders again in a new language", async () => {
    render(<T id="test.heading" message="Settings" />);
    expect(screen.getByText("Settings")).toBeTruthy();
    await act(() => switchLanguage("pseudo"));
    expect(screen.getByText(/^\[Šéţţîñĝš/)).toBeTruthy();
  });

  it("marks a message the language doesn't have yet as English, run by run, and leaves its nodes where English has them", async () => {
    await act(() => switchLanguage("de", { load: async () => flatten({ test: { translated: "Einstellungen" } }) }));
    expect(document.documentElement.lang).toBe("de");
    render(
      <>
        <p data-testid="translated">
          <T id="test.translated" message="Settings" />
        </p>
        <p data-testid="english">
          <T
            id="test.english"
            message="Signed in to {{server}} as {{user}}. {{#docs}}Read more{{/docs}}"
            values={{ server: <span className="mono">ghcr.io</span>, user: "octocat", docs: (text) => <a href="#/docs">{text}</a> }}
          />
        </p>
      </>,
    );
    expect(screen.getByTestId("translated").innerHTML).toBe("Einstellungen");
    const english = screen.getByTestId("english");
    expect(english.textContent).toBe("Signed in to ghcr.io as octocat. Read more");
    expect([...english.children].map((el) => el.tagName.toLowerCase() + (el.hasAttribute("lang") ? `[lang=${el.getAttribute("lang")}]` : ""))).toEqual(["span[lang=en]", "span", "span[lang=en]", "a"]);
    // A rule such as `.cell > .mono` still reaches the value, and the link's text is marked inside it.
    expect(english.querySelector(":scope > .mono")?.textContent).toBe("ghcr.io");
    expect(english.querySelector("a > span[lang=en]")?.textContent).toBe("Read more");
  });

  it("marks nothing in English, or in the pseudo-locale, which shows every message", async () => {
    render(
      <p data-testid="t">
        <T id="test.plain" message="Signed in to {{server}}" values={{ server: <span className="mono">ghcr.io</span> }} />
      </p>,
    );
    expect(screen.getByTestId("t").querySelector("[lang]")).toBeNull();
    await act(() => switchLanguage("pseudo"));
    expect(screen.getByTestId("t").textContent).toMatch(/^\[Šîĝñéð/);
    expect(screen.getByTestId("t").querySelector("[lang]")).toBeNull();
  });

  it("keeps the page's lang English while a language has no translations yet", async () => {
    await act(() => switchLanguage("ja", { load: async () => new Map() }));
    expect(currentLanguage().language).toBe("ja");
    expect(document.documentElement.lang).toBe("en");
    render(
      <p data-testid="t">
        <T id="test.plain" message="Settings" />
      </p>,
    );
    expect(screen.getByTestId("t").querySelector("[lang]")).toBeNull();
  });
});

describe("starting in a language", () => {
  it("loads the language before the first render", async () => {
    localStorage.setItem(PREFERENCES_KEY, JSON.stringify({ language: "pseudo" }));
    await prepareLanguage();
    expect(currentLanguage().language).toBe("pseudo");
  });

  it("doesn't wait for anything when the window will be in English", async () => {
    localStorage.setItem(PREFERENCES_KEY, JSON.stringify({ language: "en" }));
    const before = window.__quaysideIpc!.length;
    await prepareLanguage();
    expect(window.__quaysideIpc!.slice(before).map((c) => c.cmd)).toEqual([]);
    expect(currentLanguage().language).toBe("en");
  });

  it("gives React Aria the locale for dates and numbers, marked with the language", () => {
    expect(ariaLocale("de-DE", "en")).toBe("de-DE-x-ui-en");
    expect(ariaLocale("de-DE", "de")).toBe("de-DE-x-ui-de");
    expect(ariaLocale("en-US", "zh-Hans")).toBe("en-US-x-ui-zhhans");
    expect(ariaLocale(undefined, "pt-BR")).toBeUndefined();
    expect(Intl.getCanonicalLocales(ariaLocale("pt-BR", "pt-BR")!)).toEqual(["pt-BR-x-ui-ptbr"]);
  });
});
