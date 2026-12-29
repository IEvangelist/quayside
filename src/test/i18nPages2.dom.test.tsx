// @vitest-environment jsdom
/**
 * Pages F to Z change language without a reload (docs/specs/w5-i18n-sweep.md, shard w5-i18n-pages-2).
 * The whole app renders over the demo's fixtures, each page opens in English, and the window switches
 * to the pseudo-locale and back. A message of the page's own still in English after the switch, or
 * still accented after the way back, comes from a component that didn't render again: text kept in a
 * module constant, a memo without `t`, or the plain `t` in a component that never calls useT().
 *
 * Only messages that no other source file or demo fixture has as a literal are counted, so text the
 * other shards haven't moved yet, and the demo's own data, can't stand in for one of these.
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render } from "@testing-library/react";
import { MemoryRouter, useNavigate } from "react-router";
import { parseSync } from "vite";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import english from "../locales/strings.en.json";
import { flatten, switchLanguage } from "../lib/i18n";
import { pseudo } from "../lib/pseudo";

/** The shard's pages, and the id namespaces their messages use. */
const PAGES = ["ImageDetail", "Images", "KubeApp", "KubeBrowser", "Machines", "Models", "NetworkDetail", "Pods", "Ports", "QuaysideExtension", "Resources", "Security", "Storage", "Templates", "Tests", "VolumeDetail", "WindowsContainers"];
const NAMESPACES = [
  "imageDetail.",
  "images.",
  "kubeApp.",
  "kubeBrowser.",
  "machines.page.",
  "models.page.",
  "networkDetail.",
  "pods.page.",
  "ports.",
  "quaysideExtension.",
  "resources.",
  "security.page.",
  "storage.",
  "templates.page.",
  "tests.page.",
  "volumeDetail.",
  "windowsContainers.page.",
];

/** Each page, and the tabs and views that show more of its own text. */
const ROUTES = [
  "/images",
  "/images/shop-api%3Alatest",
  "/images/postgres%3A17-alpine?tab=updates",
  "/kubernetes",
  "/kubernetes?kind=pods",
  "/kubernetes?kind=helm-releases&ns=shop&name=redis",
  "/apps/k8s/shop/shop",
  "/apps/k8s/shop/shop?tab=workloads",
  "/volumes",
  "/volumes/shop_pgdata",
  "/networks",
  "/networks?view=list",
  "/networks/shop_backend",
  "/ports",
  "/pods",
  "/storage",
  "/machines",
  "/machines/wsl/Ubuntu-24.04",
  "/templates",
  "/models",
  "/tests",
  "/tests/93eeda7e-d9e6-4e4e-b870-110ba1f97e0c",
  "/security",
  "/ext/hello/home",
  "/windows-containers",
];

const SETTLE_MS = 5_000;

// Every literal in the rest of src/ and in the demo: strings, template text and JSX text.
const others = import.meta.glob<string>(["../**/*.ts", "../**/*.tsx", "../../demo/**/*.ts", "!../test/**", "!../**/*.d.ts"], { query: "?raw", import: "default", eager: true });
const ours = new Set(PAGES.map((page) => `../pages/${page}.tsx`));
const elsewhere = new Set<string>();
const collect = (node: unknown) => {
  if (!node || typeof node !== "object") return;
  if (Array.isArray(node)) return node.forEach(collect);
  const { type, value, quasis } = node as { type?: string; value?: unknown; quasis?: { value: { cooked: string | null } }[] };
  if ((type === "Literal" || type === "JSXText") && typeof value === "string") elsewhere.add(value.replace(/\s+/g, " ").trim());
  for (const q of (type === "TemplateLiteral" && quasis) || []) elsewhere.add((q.value.cooked ?? "").replace(/\s+/g, " ").trim());
  for (const [key, child] of Object.entries(node)) if (key !== "type" && child && typeof child === "object") collect(child);
};
for (const [path, code] of Object.entries(others)) {
  if (!ours.has(path)) collect(parseSync(path, code, { lang: path.endsWith(".tsx") ? "tsx" : "ts", astType: "ts" }).program);
}

/** The shard's plain messages that only its own pages show. */
const MESSAGES = new Set(
  [...flatten(english)].flatMap(([id, message]) =>
    typeof message === "string" && NAMESPACES.some((n) => id.startsWith(n)) && !message.includes("{{") && /[A-Za-z]/.test(message) && !elsewhere.has(message) ? [message] : [],
  ),
);

let navigate: (to: string) => void = () => {};

function Navigator() {
  navigate = useNavigate();
  return null;
}

async function run(ms: number) {
  for (let left = ms; left > 0; left -= 1000) {
    await act(async () => {
      await vi.advanceTimersByTimeAsync(Math.min(1000, left));
    });
  }
}

async function show(language: "pseudo" | "en") {
  await act(async () => {
    await switchLanguage(language);
  });
  await run(1_000);
}

/** Every text node and text attribute in the window, each as a whole. */
function shown(): Set<string> {
  const out = new Set<string>();
  const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {
    const text = node.nodeValue?.replace(/\s+/g, " ").trim();
    if (text) out.add(text);
  }
  const attrs = ["aria-label", "title", "placeholder", "alt", "aria-description"];
  for (const el of document.body.querySelectorAll(attrs.map((a) => `[${a}]`).join(","))) {
    for (const name of attrs) {
      const text = el.getAttribute(name)?.replace(/\s+/g, " ").trim();
      if (text) out.add(text);
    }
  }
  return out;
}

beforeAll(async () => {
  document.documentElement.dataset.platform = "windows";
  class Inert {
    observe() {}
    unobserve() {}
    disconnect() {}
    takeRecords() {
      return [];
    }
  }
  vi.stubGlobal("ResizeObserver", Inert);
  vi.stubGlobal("IntersectionObserver", Inert);
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: false, media: query, onchange: null, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {}, dispatchEvent: () => false }));
  HTMLCanvasElement.prototype.getContext = (() => null) as typeof HTMLCanvasElement.prototype.getContext;
  Element.prototype.scrollTo = () => {};
  Element.prototype.scrollIntoView = () => {};
  if (!("fonts" in document)) Object.defineProperty(document, "fonts", { configurable: true, value: { ready: Promise.resolve(), addEventListener() {}, removeEventListener() {} } });

  window.history.replaceState(null, "", "/?flags=preview-languages,local-models,linux-machines,windows-containers,quayside-extensions");
  const { installMocks } = await import("../../demo/fixtures/mock");
  installMocks({ log: true });
  await Promise.all([
    import("../pages/ImageDetail"),
    import("../pages/Images"),
    import("../pages/KubeApp"),
    import("../pages/KubeBrowser"),
    import("../pages/Machines"),
    import("../pages/Models"),
    import("../pages/NetworkDetail"),
    import("../pages/Pods"),
    import("../pages/Ports"),
    import("../pages/QuaysideExtension"),
    import("../components/extensions/Frame"),
    import("../pages/Resources"),
    import("../pages/Security"),
    import("../pages/Storage"),
    import("../components/WslDoctor"),
    import("../pages/Templates"),
    import("../pages/Tests"),
    import("../pages/VolumeDetail"),
    import("../pages/WindowsContainers"),
  ]);
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "setImmediate", "clearImmediate", "Date", "requestAnimationFrame", "cancelAnimationFrame"] });
}, 60_000);

afterAll(async () => {
  await switchLanguage("en");
  cleanup();
  vi.useRealTimers();
});

describe("pages F to Z", () => {
  it("show every message of their own in a new language without a reload, and in English again after", async () => {
    const { App } = await import("../App");
    const { ActivityProvider } = await import("../lib/activity");
    const { EngineProvider } = await import("../lib/engine");
    const { PreferencesProvider } = await import("../lib/preferences");
    const { UiProvider } = await import("../lib/ui");
    const { UpdatesProvider } = await import("../lib/updates");
    const { ContextMenuProvider } = await import("../lib/contextMenu");
    const client = new QueryClient({ defaultOptions: { queries: { retry: (failures, error) => failures < 1 && (error as { code?: string }).code !== "engineChanged" } } });
    render(
      <PreferencesProvider>
        <QueryClientProvider client={client}>
          <MemoryRouter initialEntries={["/images"]}>
            <ActivityProvider>
              <EngineProvider>
                <UpdatesProvider>
                  <UiProvider>
                    <ContextMenuProvider>
                      <Navigator />
                      <App />
                    </ContextMenuProvider>
                  </UiProvider>
                </UpdatesProvider>
              </EngineProvider>
            </ActivityProvider>
          </MemoryRouter>
        </QueryClientProvider>
      </PreferencesProvider>,
    );
    expect(MESSAGES.size, "messages only these pages show").toBeGreaterThan(300);

    const problems: string[] = [];
    for (const route of ROUTES) {
      await act(async () => navigate(route));
      await run(SETTLE_MS);
      const before = [...shown()].filter((text) => MESSAGES.has(text));
      if (!before.length) problems.push(`${route}: shows none of its own messages`);

      await show("pseudo");
      const accented = shown();
      for (const text of MESSAGES) if (accented.has(text)) problems.push(`${route}: still English in the pseudo-locale: ${JSON.stringify(text)}`);
      if (before.length && !before.some((text) => accented.has(pseudo(text)))) problems.push(`${route}: nothing changed to the pseudo-locale`);

      await show("en");
      const back = shown();
      for (const text of MESSAGES) if (back.has(pseudo(text))) problems.push(`${route}: still accented back in English: ${JSON.stringify(text)}`);
    }
    expect(problems).toEqual([]);
  }, 180_000);
});
