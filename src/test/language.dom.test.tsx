// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, useLocation } from "react-router";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import { installMocks } from "../../demo/fixtures/mock";
import { LanguagePicker, LanguageStatus } from "../components/LanguagePicker";
import { ariaLocale, LanguageProvider, prepareLanguage } from "../components/LanguageProvider";
import { call } from "../lib/api";
import { FEATURES_KEY, type Feature, type FeaturesView } from "../lib/features";
import { currentLanguage, flatten, switchLanguage, T, useT } from "../lib/i18n";
import { SettingLocked } from "../lib/policy";
import { managedPreferences, PREFERENCES_KEY, PreferencesProvider } from "../lib/preferences";

const flag = (on: boolean, over: Partial<Feature> = {}): Feature => ({
  id: "preview-languages",
  title: "Preview languages",
  summary: "Lists machine-translated languages under Appearance.",
  effects: [{ kind: "changes", text: "Shows machine-translated languages" }],
  docs: "settings#language",
  restart: false,
  shipped: true,
  on,
  active: on,
  hidden: false,
  lock: null,
  available: true,
  reason: null,
  confirmed: on,
  ...over,
});
const view = (f: Feature): FeaturesView => ({ features: [f], environment: null });

beforeAll(() => installMocks({ log: true }));

afterEach(async () => {
  cleanup();
  localStorage.clear();
  await act(() => switchLanguage("en"));
});

function Where() {
  const location = useLocation();
  return <output data-testid="where">{location.pathname + location.search}</output>;
}

function Heading() {
  const t = useT();
  return <h1>{t("settings.title", "Settings")}</h1>;
}

function renderLanguage({ features, language, locked = false }: { features: FeaturesView; language?: string; locked?: boolean }) {
  localStorage.setItem(PREFERENCES_KEY, JSON.stringify(language ? { language } : {}));
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  client.setQueryData(FEATURES_KEY, features);
  render(
    <PreferencesProvider>
      <QueryClientProvider client={client}>
        <LanguageProvider>
          <MemoryRouter initialEntries={["/settings?section=appearance"]}>
            <Heading />
            <SettingLocked.Provider value={locked}>
              <LanguagePicker />
            </SettingLocked.Provider>
            <LanguageStatus />
            <Where />
          </MemoryRouter>
        </LanguageProvider>
      </QueryClientProvider>
    </PreferencesProvider>,
  );
  return client;
}

describe("Settings > Appearance > Language", () => {
  it("offers System and English while Preview languages is off, and Labs to turn it on", async () => {
    renderLanguage({ features: view(flag(false)) });
    expect(screen.getByRole("radiogroup", { name: "Language" })).toBeTruthy();
    expect((screen.getByRole("radio", { name: "System" }) as HTMLInputElement).checked).toBe(true);
    expect(screen.getByRole("radio", { name: "English" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: /^Language/ })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Turn On in Labs" }));
    expect(screen.getByTestId("where").textContent).toBe("/settings?section=labs&confirm=preview-languages");
  });

  it("keeps a Preview language chosen before for when Preview languages is on again", async () => {
    renderLanguage({ features: view(flag(false, { lock: { by: "policy", rule: "off", source: "HKLM" } })), language: "de" });
    expect(await screen.findByText("Deutsch comes back when Preview languages is on.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Turn On in Labs" })).toBeNull();
    expect(currentLanguage().language).toBe("en");
  });

  it("lists each Preview language in itself with how much is translated, and switches to it", async () => {
    renderLanguage({ features: view(flag(true)) });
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
    renderLanguage({ features: view(flag(true)), language: "pseudo" });
    await waitFor(() => expect(screen.getByRole("heading").textContent).toMatch(/^\[Šéţţîñĝš/));
    expect(document.documentElement.lang).toBe("en-XA");
    expect(screen.getByText(/^\[Ţéẋţ ƒŕöɱ Ǫûáýšîðé'š çáţáļöĝ/)).toBeTruthy();
  });

  it("goes back to English when Preview languages is turned off", async () => {
    const client = renderLanguage({ features: view(flag(true)), language: "pseudo" });
    await waitFor(() => expect(document.documentElement.lang).toBe("en-XA"));
    act(() => client.setQueryData(FEATURES_KEY, view(flag(false))));
    await waitFor(() => expect(screen.getByRole("heading").textContent).toBe("Settings"));
    expect(document.documentElement.lang).toBe("en");
    expect(screen.getByText("Pseudo-locale comes back when Preview languages is on.")).toBeTruthy();
  });

  it("can't be changed while the organization's policy sets it", () => {
    renderLanguage({ features: view(flag(true)), locked: true });
    expect(screen.getByRole("button", { name: /Language/ }).hasAttribute("disabled")).toBe(true);
    cleanup();
    renderLanguage({ features: view(flag(false)), locked: true });
    expect((screen.getByRole("radio", { name: "English" }) as HTMLInputElement).disabled).toBe(true);
    expect(managedPreferences({ managed: true, sources: [], entries: [], unknown: [], issues: [], readMs: 0, settings: [{ key: "language", value: "ja", locked: true, source: "HKLM" }] }).locked).toEqual({ language: "ja" });
    expect(managedPreferences({ managed: true, sources: [], entries: [], unknown: [], issues: [], readMs: 0, settings: [{ key: "language", value: "tlh", locked: true, source: "HKLM" }] }).locked).toEqual({});
  });

  it("says when a language couldn't load, stays in the one it shows, and tries again", async () => {
    renderLanguage({ features: view(flag(true)) });
    await act(() => switchLanguage("fr", { load: () => Promise.reject(new Error("the chunk is missing")) }));
    expect(screen.getByRole("alert").textContent).toBe("Couldn't load Français, so Quayside stays in English: the chunk is missing");
    expect(document.documentElement.lang).toBe("en");
    await userEvent.click(screen.getByRole("button", { name: "Try Again" }));
    await waitFor(() => expect(document.documentElement.lang).toBe("fr"));
    expect(screen.queryByRole("alert")).toBeNull();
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
  it("asks for the flags and loads the language before the first render when the setting could pick one", async () => {
    await call("features_set", { id: "preview-languages", on: true });
    localStorage.setItem(PREFERENCES_KEY, JSON.stringify({ language: "pseudo" }));
    const client = new QueryClient();
    await prepareLanguage(client);
    expect(currentLanguage().language).toBe("pseudo");
    expect((client.getQueryData(FEATURES_KEY) as FeaturesView).features.find((f) => f.id === "preview-languages")?.on).toBe(true);
    await call("features_set", { id: "preview-languages", on: false });
  });

  it("doesn't wait for anything when the window will be in English", async () => {
    localStorage.setItem(PREFERENCES_KEY, JSON.stringify({ language: "en" }));
    const before = window.__quaysideIpc!.length;
    await prepareLanguage(new QueryClient());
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
