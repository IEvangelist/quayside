// @vitest-environment jsdom
/**
 * The Models page (Labs flag local-models) over the demo's fixtures: what it lists, Test, Pull,
 * Use for Quayside AI and Remove, and that it asks nothing while the flag is off.
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { handlers, type Handler } from "../../demo/fixtures/handlers";
import { installMocks } from "../../demo/fixtures/mock";
import { ActivityProvider } from "../lib/activity";
import { EngineProvider, useEngine } from "../lib/engine";
import type { FeaturesView } from "../lib/features";
import type { ModelsView, Server } from "../lib/models";
import { PreferencesProvider } from "../lib/preferences";
import { UiProvider } from "../lib/ui";
import { ModelsPage } from "../pages/Models";

beforeAll(() => {
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: false, media: query, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} }));
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  Element.prototype.scrollIntoView = () => {};
  installMocks();
});

const original = { ...handlers };
afterEach(() => {
  cleanup();
  Object.assign(handlers, original);
});

function answer(command: string, handler: Handler) {
  const spy = vi.fn(handler);
  handlers[command] = spy;
  return spy;
}

/** Labs with Local models on, off, or held off by the organization. */
function flag(state: "on" | "off" | "locked") {
  answer("features_list", () => {
    const view = original.features_list({}) as FeaturesView;
    return {
      ...view,
      features: view.features.map((f) =>
        f.id === "local-models"
          ? { ...f, on: state === "on", active: state === "on", lock: state === "locked" ? { by: "policy", rule: "off", source: "HKLM\\SOFTWARE\\Policies\\Quayside" } : null }
          : f,
      ),
    };
  });
}

function Connected() {
  const { phase, active } = useEngine();
  return phase === "ready" && active ? <ModelsPage /> : null;
}

async function renderModels(route = "/models") {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <PreferencesProvider>
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={[route]}>
          <ActivityProvider>
            <EngineProvider onDisconnect={() => {}}>
              <UiProvider>
                <main id="main">
                  <Connected />
                </main>
              </UiProvider>
            </EngineProvider>
          </ActivityProvider>
        </MemoryRouter>
      </QueryClientProvider>
    </PreferencesProvider>,
  );
  await screen.findByRole("heading", { level: 1, name: "Models" }, { timeout: 10_000 });
}

const table = (server: string) => screen.getByRole("grid", { name: `${server} models` });
const row = (server: string, model: string) => within(table(server)).getByRole("row", { name: new RegExp(model.replace(/[.*+?^${}()|[\]\\/]/g, "\\$&")) });

describe("the Models page", () => {
  it("lists each server's models with their size, context and whether they fit the GPU", async () => {
    flag("on");
    await renderModels();
    await screen.findByRole("grid", { name: "Ollama models" });
    expect(screen.getByText("6 models on 2 servers")).toBeTruthy();
    expect(screen.getByText(/NVIDIA GeForce RTX 4070/)).toBeTruthy();
    expect(screen.getByText("Version 0.40.26")).toBeTruthy();
    expect(screen.getByText("http://127.0.0.1:11434/v1")).toBeTruthy();

    const loaded = within(row("Ollama", "llama3.2:3b"));
    expect(loaded.getByText("2 GB")).toBeTruthy();
    expect(loaded.getByText("Fits the GPU")).toBeTruthy();
    expect(loaded.getByText(/Uses 3.3 GB of 12.9 GB/)).toBeTruthy();
    expect(within(row("Ollama", "qwen3:30b")).getByText("60% on the GPU")).toBeTruthy();
    const embedding = within(row("Ollama", "nomic-embed-text:latest"));
    expect(embedding.getByText("Embedding")).toBeTruthy();
    expect(embedding.queryByRole("button", { name: /^Test / })).toBeNull();

    // LM Studio keeps its own models: no Pull, and Remove says where it happens.
    expect(within(row("LM Studio", "google/gemma-3-12b")).getByRole("button", { name: "Test google/gemma-3-12b" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Pull a Model into LM Studio…" })).toBeNull();
    expect(screen.getByRole("button", { name: "Pull a Model into Ollama…" })).toBeTruthy();

    const missing = screen.getByRole("list", { name: "Servers that aren't running", hidden: true });
    expect(within(missing).getByText("Docker Model Runner")).toBeTruthy();
    expect(within(missing).getByText("127.0.0.1:12434")).toBeTruthy();
    expect(within(missing).getByText(/didn't find Foundry Local's foundry command/)).toBeTruthy();
  });

  it("asks nothing while Local models is off, and offers Labs", async () => {
    flag("off");
    const scan = answer("models_scan", original.models_scan);
    await renderModels();
    expect(await screen.findByRole("heading", { name: "Local models is off" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Turn On in Labs" })).toBeTruthy();
    expect(scan).not.toHaveBeenCalled();
  });

  it("says when the organization turned it off, without a way to turn it on", async () => {
    flag("locked");
    await renderModels();
    expect(await screen.findByRole("heading", { name: "Your organization turned off local models" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Turn On in Labs" })).toBeNull();
  });

  it("warns when a server answers other devices without a key, with the command that fixes it", async () => {
    flag("on");
    answer("models_scan", () => {
      const view = original.models_scan({}) as ModelsView;
      return {
        ...view,
        servers: view.servers.map((s: Server) =>
          s.provider === "ollama" ? { ...s, exposure: { listens: ["0.0.0.0:11434"], fix: "Set OLLAMA_HOST to 127.0.0.1 for the Ollama server, then quit Ollama and start it again.", snippet: "setx OLLAMA_HOST 127.0.0.1:11434" } } : s,
        ),
      };
    });
    await renderModels();
    const warning = await screen.findByRole("alert");
    expect(within(warning).getByText("Other devices on your network can use Ollama")).toBeTruthy();
    expect(within(warning).getByText("0.0.0.0:11434")).toBeTruthy();
    expect(within(warning).getByText(/Quayside doesn't change Ollama's settings/)).toBeTruthy();
    expect(within(warning).getByText("setx OLLAMA_HOST 127.0.0.1:11434")).toBeTruthy();
    expect(screen.getByText("Open to your network")).toBeTruthy();
  });

  it("tests a model with the one prompt, then says how fast it answered", async () => {
    flag("on");
    const test = answer("models_test", original.models_test);
    await renderModels();
    const user = userEvent.setup();
    await user.click(await screen.findByRole("button", { name: "Test llama3.2:3b" }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText("In one short sentence, what does a container image hold?")).toBeTruthy();
    await waitFor(() => expect(within(dialog).getByRole("status").textContent).toMatch(/^Answered in [\d.]+\s?s\.$/), { timeout: 5_000 });
    expect(within(dialog).getByText(/A container image holds an app/)).toBeTruthy();
    expect(within(dialog).getByText("78 tokens/s")).toBeTruthy();
    expect(test.mock.calls[0][0]).toMatchObject({ server: { provider: "ollama", address: "http://127.0.0.1:11434" }, model: "llama3.2:3b" });
    expect(within(dialog).getByRole("button", { name: "Use for Quayside AI…" })).toBeTruthy();
  });

  it("pulls a model into Ollama as an Activity job, after checking the name", async () => {
    flag("on");
    const pull = answer("models_pull", original.models_pull);
    await renderModels();
    const user = userEvent.setup();
    await user.click(await screen.findByRole("button", { name: "Pull a Model…" }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText(/downloads it from its library at ollama.com/)).toBeTruthy();
    const field = within(dialog).getByRole("textbox", { name: "Model for Ollama" });
    await user.type(field, "--rm");
    await user.click(within(dialog).getByRole("button", { name: "Pull" }));
    expect(await within(dialog).findByText("--rm isn't a model name Quayside can use.")).toBeTruthy();
    await user.clear(field);
    await user.type(field, "qwen3:8b");
    await user.click(within(dialog).getByRole("button", { name: "Pull" }));
    expect(await within(dialog).findByText("Ollama already has qwen3:8b.")).toBeTruthy();
    await user.click(within(dialog).getByRole("button", { name: "Use qwen3:0.6b" }));
    await user.click(within(dialog).getByRole("button", { name: "Pull" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(pull.mock.calls[0][0]).toMatchObject({ server: { provider: "ollama", address: "http://127.0.0.1:11434" }, model: "qwen3:0.6b" });
    // Under its server while it runs, then in the list.
    expect(await screen.findByRole("list", { name: "Pulling into Ollama" })).toBeTruthy();
    await within(table("Ollama")).findByRole("row", { name: /qwen3:0\.6b/ }, { timeout: 8_000 });
  });

  it("uses a model for Quayside AI through the AI settings, after showing what changes", async () => {
    flag("on");
    const save = answer("ai_settings_save", original.ai_settings_save);
    await renderModels();
    const user = userEvent.setup();
    await screen.findByRole("grid", { name: "Ollama models" });
    await user.click(within(row("Ollama", "qwen3:8b")).getByRole("button", { name: "More actions for qwen3:8b" }));
    await user.click(await screen.findByRole("menuitem", { name: "Use for Quayside AI…" }));
    const dialog = await screen.findByRole("alertdialog");
    const change = within(dialog).getByRole("table", { name: "What changes in AI setup" });
    expect(within(change).getByText("GitHub Copilot")).toBeTruthy();
    expect(within(change).getByText("Local Model")).toBeTruthy();
    expect(within(change).getByText("http://127.0.0.1:11434/v1")).toBeTruthy();
    expect(document.activeElement?.textContent).toBe("Cancel");
    await user.click(within(dialog).getByRole("button", { name: "Use This Model" }));
    await waitFor(() => expect(save).toHaveBeenCalledTimes(1));
    expect(save.mock.calls[0][0].settings).toMatchObject({ provider: "local", localPreset: "ollama", localEndpoint: "http://127.0.0.1:11434/v1", localModel: "qwen3:8b" });
    expect(await within(row("Ollama", "qwen3:8b")).findByText("Quayside AI")).toBeTruthy();
  });

  it("removes a model from Ollama once confirmed", async () => {
    flag("on");
    const remove = answer("models_remove", original.models_remove);
    await renderModels();
    const user = userEvent.setup();
    await screen.findByRole("grid", { name: "Ollama models" });
    await user.click(within(row("Ollama", "qwen3:30b")).getByRole("button", { name: "More actions for qwen3:30b" }));
    await user.click(await screen.findByRole("menuitem", { name: "Remove…" }));
    const dialog = await screen.findByRole("alertdialog");
    expect(within(dialog).getByText("Remove qwen3:30b from Ollama?")).toBeTruthy();
    expect(within(dialog).getByText(/deletes its copy, 18.6 GB/)).toBeTruthy();
    await user.click(within(dialog).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(remove).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(within(table("Ollama")).queryByRole("row", { name: /qwen3:30b/ })).toBeNull());
  });

  it("says when no server is running, and when looking fails", async () => {
    flag("on");
    answer("models_scan", () => {
      const view = original.models_scan({}) as ModelsView;
      return { ...view, servers: view.servers.map((s: Server) => ({ ...s, state: { kind: "notFound" }, models: [] })) };
    });
    await renderModels();
    expect(await screen.findByRole("heading", { name: "No model servers are running" })).toBeTruthy();
    expect(screen.getByText("No servers running")).toBeTruthy();
    cleanup();

    answer("models_scan", () => Promise.reject({ code: "io", message: "Access is denied. (os error 5)", detail: null }));
    await renderModels();
    expect(await screen.findByText("Couldn't look for model servers")).toBeTruthy();
    expect(screen.getByText("Access is denied. (os error 5)")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Try Again" })).toBeTruthy();
  });
});
