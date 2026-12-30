// @vitest-environment jsdom
// Portability, remote engines and container operations in the pseudo-locale (docs/specs/w5-i18n-sweep.md,
// w5-i18n-mopup-ops): each page and dialog renders against the demo's fixtures, and once every message
// the pseudo-locale put in brackets is taken out, no English is left. Text an engine sends (findings,
// a skipped item's reason, what a copy leaves out) stays English by design, so the check leaves it out.
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, screen, within } from "@testing-library/react";
import { useEffect, useRef, type ReactNode } from "react";
import { MemoryRouter, Route, Routes } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { handlers } from "../../demo/fixtures/handlers";
import { installMocks } from "../../demo/fixtures/mock";
import { SHOP_FILE } from "../../demo/fixtures/world";
import { ActivityProvider } from "../lib/activity";
import { closeContainerOp, openContainerOp, type ContainerOp } from "../lib/containerOps";
import { EngineProvider, useEngine } from "../lib/engine";
import { switchLanguage, t } from "../lib/i18n";
import { setMoveState } from "../lib/move";
import { PreferencesProvider } from "../lib/preferences";
import { useContainers } from "../lib/queries";
import { closeAddRemote, openAddRemote } from "../lib/remoteEngines";
import { UiProvider } from "../lib/ui";
import { UpdatesProvider } from "../lib/updates";

const { MovePage } = await import("../pages/Move");
const { ContainerDetailPage } = await import("../pages/ContainerDetail");
const { PaletteBody } = await import("../components/PaletteBody");
const { RemoteEngineDialogHost } = await import("../components/RemoteEngines");
const { default: ContainerOpsDialogs } = await import("../components/ContainerOpsDialogs");
const { PortabilityPanel } = await import("../components/Portability");

beforeAll(() => {
  vi.stubGlobal("ResizeObserver", class {
    observe() {}
    unobserve() {}
    disconnect() {}
  });
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: false, media: query, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} }));
  HTMLCanvasElement.prototype.getContext = (() => null) as typeof HTMLCanvasElement.prototype.getContext;
  Element.prototype.scrollIntoView = () => {};
  installMocks();
});

const original = { ...handlers };
afterEach(async () => {
  act(() => {
    closeAddRemote();
    closeContainerOp();
    setMoveState({ request: null, progress: null, running: false, error: null, jobId: null });
  });
  cleanup();
  Object.assign(handlers, original);
  await act(() => switchLanguage("en"));
});

/** Words a sentence has and a name, a reference or a number doesn't. */
const ENGLISH = /\b(the|and|with|from|into|your|this|that|these|there|what|when|while|which|will|isn't|can't|couldn't|don't|doesn't|didn't|nothing|every|only|after|before|about|here|than|they|their|it's|its|has|have|was|were|not|but|for|you)\b/i;
const TEXT_ATTRIBUTES = ["aria-label", "title", "placeholder", "alt", "aria-description"];

/** What's left of some text once each message the pseudo-locale bracketed is taken out, nested ones too. */
function outsideMessages(text: string): string {
  let rest = text;
  for (let before = ""; before !== rest; ) {
    before = rest;
    rest = rest.replace(/\[[^[\]]*\]/g, " ");
  }
  return rest.replace(/\s+/g, " ").trim();
}

/**
 * English left on screen in the pseudo-locale: text and the attributes people read, outside every
 * message. Names, references and commands (`translate="no"`, `.mono`, `code`) and what `skip` matches
 * are left out.
 */
function englishLeft(root: Element, skip: string[] = []): string[] {
  const copy = root.cloneNode(true) as Element;
  for (const node of copy.querySelectorAll(["[translate='no']", ".mono", "code", "svg", ...skip].join(","))) node.remove();
  const walker = document.createTreeWalker(copy, NodeFilter.SHOW_TEXT);
  const words: string[] = [];
  for (let node = walker.nextNode(); node; node = walker.nextNode()) words.push(node.nodeValue ?? "");
  const texts = [words.join(" "), ...[copy, ...copy.querySelectorAll("*")].flatMap((e) => TEXT_ATTRIBUTES.map((a) => e.getAttribute(a) ?? ""))];
  return texts.map(outsideMessages).filter((text) => ENGLISH.test(text));
}

function Ready({ children }: { children: ReactNode }) {
  const { phase, active } = useEngine();
  return phase === "ready" && active ? <>{children}</> : null;
}

function renderAt(path: string, routes: ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <PreferencesProvider>
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={[path]}>
          <ActivityProvider>
            <EngineProvider onDisconnect={() => {}}>
              <UpdatesProvider>
                <UiProvider>
                  <main id="main">
                    <Ready>
                      <Routes>{routes}</Routes>
                    </Ready>
                  </main>
                </UiProvider>
              </UpdatesProvider>
            </EngineProvider>
          </ActivityProvider>
        </MemoryRouter>
      </QueryClientProvider>
    </PreferencesProvider>,
  );
}

const pseudo = async () => act(() => switchLanguage("pseudo"));
const SLOW = { timeout: 10_000 };

describe("in the pseudo-locale, no English is left", () => {
  it("on the Move page's lists", async () => {
    await pseudo();
    renderAt("/move", <Route path="/move" element={<MovePage />} />);
    await screen.findByText(t("move.footer.choose", "Choose what to move. Volumes and images an app or container uses come with it."), undefined, SLOW);
    expect(screen.getByRole("heading", { name: t("move.title", "Move to Another Engine") })).toBeTruthy();
    expect(englishLeft(document.getElementById("main")!, [".move-pick-note", ".finding"])).toEqual([]);
  }, 20_000);

  it("in a move's results, its counts and each item's kind and status", async () => {
    await pseudo();
    act(() =>
      setMoveState({
        request: { source: "docker", target: "wslc", apps: ["shop"], containers: [], volumes: ["pgdata"], images: [] },
        progress: {
          items: [
            { kind: "app", name: "shop", status: "done", detail: null },
            { kind: "volume", name: "pgdata", status: "failed", detail: null },
            { kind: "image", name: "redis:7", status: "skipped", detail: null },
          ],
          line: null,
        },
        running: false,
        error: null,
        jobId: null,
      }),
    );
    renderAt("/move", <Route path="/move" element={<MovePage />} />);
    const items = await screen.findByRole("list", { name: t("move.items.label", "What's moving") }, SLOW);
    expect(within(items).getByText(t("move.status.failed", "Failed"))).toBeTruthy();
    expect(within(items).getByText(t("move.kind.volume", "Volume"))).toBeTruthy();
    const result = t("move.done.movedFailedSkipped", { one: "{{count}} item moved, {{failed}} failed, {{skipped}} skipped.", other: "{{count}} items moved, {{failed}} failed, {{skipped}} skipped." }, { count: 1, failed: 1, skipped: 1 });
    expect(screen.getByText((_, e) => e?.tagName === "SPAN" && !!e.textContent?.startsWith(result))).toBeTruthy();
    expect(englishLeft(document.getElementById("main")!)).toEqual([]);
  }, 20_000);

  it("on a container's page", async () => {
    await pseudo();
    renderAt("/containers/shop-api-1?tab=stats", <Route path="/containers/:id" element={<ContainerDetailPage />} />);
    await screen.findByRole("tab", { name: t("containerDetail.stats", "Stats") }, SLOW);
    await screen.findByText(t("containerDetail.statsPanel.cpu", "CPU"), undefined, SLOW);
    expect(screen.getByRole("group", { name: t("containerDetail.containerActions", "Container actions") })).toBeTruthy();
    expect(englishLeft(document.getElementById("main")!, [".terminal-host"])).toEqual([]);
  }, 20_000);

  it("in the command palette", async () => {
    await pseudo();
    renderAt("/containers/shop-api-1", <Route path="*" element={<PaletteBody close={() => {}} />} />);
    await screen.findByText(t("palette.go.containers", "Go to Containers"), undefined, SLOW);
    expect(screen.getByRole("searchbox", { name: t("palette.search.label", "Search commands") })).toBeTruthy();
    expect(englishLeft(document.getElementById("main")!)).toEqual([]);
  }, 20_000);

  it("finds the English when the window is in English, so the checks above can fail", async () => {
    renderAt("/move", <Route path="/move" element={<MovePage />} />);
    await screen.findByText("Choose what to move. Volumes and images an app or container uses come with it.", undefined, SLOW);
    expect(englishLeft(document.getElementById("main")!, [".move-pick-note", ".finding"])).not.toEqual([]);
  }, 20_000);

  it("in Add a Remote Engine", async () => {
    await pseudo();
    renderAt("/", <Route path="*" element={<RemoteEngineDialogHost />} />);
    act(() => openAddRemote());
    const dialog = await screen.findByRole("dialog", { name: t("addRemoteEngine.title.add", "Add a Remote Engine") }, SLOW);
    expect(within(dialog).getByRole("button", { name: t("addRemoteEngine.test.start", "Test Connection") })).toBeTruthy();
    expect(englishLeft(dialog)).toEqual([]);
  }, 20_000);

  it.each<[ContainerOp, () => string]>([
    ["rename", () => t("containerOpsDialogs.rename.title", "Rename {{name}}", { name: "shop-api-1" })],
    ["commit", () => t("containerOpsDialogs.commit.title", "Commit {{name}} to an Image", { name: "shop-api-1" })],
  ])("in %s", async (op, title) => {
    await pseudo();
    renderAt("/", <Route path="*" element={<OpenOp op={op} />} />);
    const dialog = await screen.findByRole("dialog", { name: title() }, SLOW);
    expect(englishLeft(dialog)).toEqual([]);
  }, 20_000);

  it("in Duplicate with This Changed", async () => {
    await pseudo();
    renderAt("/", <Route path="*" element={<OpenOp op="duplicate" changes={{ ids: ["loopback", "drop:init", "restart:always"], for: "Podman" }} />} />);
    const dialog = await screen.findByRole("dialog", undefined, SLOW);
    await within(dialog).findByRole("textbox", { name: t("containerOpsDialogs.duplicate.name", "Name") }, SLOW);
    expect(within(dialog).getByText(t("containerOps.duplicate.changes.title", "Changed for {{engine}}", { engine: "Podman" }))).toBeTruthy();
    expect(englishLeft(dialog, [".ops-left-out li"])).toEqual([]);
  }, 20_000);

  it("on an app's Portability tab", async () => {
    await pseudo();
    renderAt("/apps/shop?tab=portability", <Route path="*" element={<PortabilityPanel name="shop" file={SHOP_FILE} />} />);
    await screen.findByRole("heading", { name: t("portability.matrix.title", "Every engine") }, SLOW);
    expect(screen.getByRole("radiogroup", { name: t("portability.engines.label", "Engines") })).toBeTruthy();
    expect(englishLeft(document.getElementById("main")!, [".finding", ".portability-caveat", ".portability-setting"])).toEqual([]);
  }, 20_000);
});

/** Opens one of the container operations on the demo's shop-api-1 once the list has it. */
function OpenOp({ op, changes }: { op: ContainerOp; changes?: { ids: string[]; for: string } }) {
  const container = useContainers().data?.find((c) => c.name === "shop-api-1");
  const opened = useRef(false);
  useEffect(() => {
    if (!container || opened.current) return;
    opened.current = true;
    openContainerOp(op, container, changes);
  }, [container, op, changes]);
  return <ContainerOpsDialogs />;
}
