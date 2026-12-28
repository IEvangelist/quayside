import { describe, expect, it } from "vitest";
import type { AppContainer, AppModel } from "../lib/api";
import { layoutAppGraph, modelNode } from "../lib/apps";
import { aiBlock, aiPatch, fitOf, nameProblem, pullOf, pullTitle, servedByText, summary, usedForAi, type AppModelInfo, type GpuSummary, type Model, type ModelsView } from "../lib/models";
import type { AiView } from "../lib/ai";

const GPU: GpuSummary = { name: "NVIDIA GeForce RTX 4070", memoryBytes: 12_000_000_000, shared: false };
const model = (m: Partial<Model>): Model => ({ id: "m", kind: "chat", fit: { lamp: "unknown", measured: false }, ...m });

describe("a model's GPU fit", () => {
  it("is a lamp and a word, with the memory it needs against the GPU's", () => {
    const fits = fitOf(model({ sizeBytes: 2e9, fit: { lamp: "fits", needBytes: 3e9, context: 4096, onGpu: 1, measured: false } }), GPU);
    expect([fits.lamp.tone, fits.lamp.label, fits.line, fits.fill, fits.over]).toEqual(["ok", "Fits the GPU", "Needs about 3 GB of 12 GB", 0.25, false]);

    const partly = fitOf(model({ fit: { lamp: "partly", needBytes: 20e9, onGpu: 0.6, measured: false } }), GPU);
    expect([partly.lamp.tone, partly.lamp.label, partly.line, partly.fill, partly.over]).toEqual(["warn", "60% on the GPU", "Needs about 20 GB, more than 12 GB", 1, true]);

    const measured = fitOf(model({ fit: { lamp: "fits", needBytes: 3.3e9, onGpu: 1, measured: true } }), GPU);
    expect(measured.line).toBe("Uses 3.3 GB of 12 GB");
  });

  it("says when a model runs on the CPU, and when its size is unknown", () => {
    const cpu = fitOf(model({ fit: { lamp: "cpu", needBytes: 3e9, onGpu: 0, measured: false } }), undefined);
    expect([cpu.lamp.label, cpu.line, cpu.fill]).toEqual(["Runs on the CPU", "Needs about 3 GB", null]);
    const unknown = fitOf(model({}), GPU);
    expect([unknown.lamp.label, unknown.line, unknown.fill]).toEqual(["Size unknown", null, null]);
  });
});

describe("model names", () => {
  it("are checked as the backend checks them", () => {
    for (const ok of ["llama3.2:1b", "ai/smollm2:360M-Q4_K_M", "hf.co/bartowski/Llama-3.2-1B-Instruct-GGUF:Q4_K_M", "qwen3@sha256:abc"]) expect(nameProblem(ok), ok).toBeNull();
    for (const bad of ["", "--rm", "/etc/passwd", "../x", "a//b", "a b", "a;b", "x".repeat(257)]) expect(nameProblem(bad), bad).not.toBeNull();
    expect(nameProblem("  ")).toBe("Type the model's name.");
  });

  it("round-trip through a pull's Activity title", () => {
    expect(pullOf(pullTitle("ai/smollm2", { name: "Docker Model Runner" }))).toEqual({ model: "ai/smollm2", server: "Docker Model Runner" });
    expect(pullOf("Pull nginx:1.29")).toBeNull();
  });
});

describe("Use for Quayside AI", () => {
  const ai = (settings: Partial<AiView["settings"]>, managed?: AiView["managed"]): AiView =>
    ({
      settings: { provider: "copilot", localPreset: "ollama", localEndpoint: "", localModel: "", ...settings },
      managed,
    }) as AiView;

  it("saves the server's API and the model under the right preset", () => {
    expect(aiPatch({ provider: "ollama", api: "http://127.0.0.1:11434/v1" }, "qwen3:8b")).toEqual({ provider: "local", localPreset: "ollama", localEndpoint: "http://127.0.0.1:11434/v1", localModel: "qwen3:8b" });
    expect(aiPatch({ provider: "foundryLocal", api: "http://127.0.0.1:60123/v1" }, "phi-4-mini").localPreset).toBe("foundryLocal");
    expect(aiPatch({ provider: "lmStudio", api: "http://127.0.0.1:1234/v1" }, "qwen/qwen3-4b").localPreset).toBe("other");
  });

  it("knows the model the AI uses now, and when it can't use one", () => {
    const server = { provider: "ollama" as const, api: "http://127.0.0.1:11434/v1" };
    expect(usedForAi(ai({ provider: "local", localEndpoint: "http://127.0.0.1:11434/v1/", localModel: "qwen3:8b" }), server, "qwen3:8b")).toBe(true);
    expect(usedForAi(ai({ provider: "copilot", localEndpoint: "http://127.0.0.1:11434/v1", localModel: "qwen3:8b" }), server, "qwen3:8b")).toBe(false);
    expect(aiBlock(ai({}), model({ id: "nomic-embed-text", kind: "embedding" }))).toMatch(/embedding model/);
    expect(aiBlock(ai({}, { allowed: ["copilot"], source: "policy.json" }), model({}))).toMatch(/organization/);
    expect(aiBlock(ai({}, { allowed: ["copilot", "local"], source: "policy.json" }), model({}))).toBeNull();
  });
});

describe("the page's summary", () => {
  it("counts models on the servers that answered", () => {
    const view = (servers: { state: "running" | "notFound"; models: number }[]): ModelsView => ({
      servers: servers.map((s, i) => ({ provider: "ollama", name: `s${i}`, state: { kind: s.state }, address: "", api: "", models: Array.from({ length: s.models }, (_, j) => model({ id: `m${j}` })), manages: true, ms: 0 })),
      checkedMs: 0,
      tookMs: 0,
    });
    expect(summary(view([{ state: "running", models: 3 }, { state: "notFound", models: 0 }]))).toBe("3 models on 1 server");
    expect(summary(view([{ state: "notFound", models: 0 }]))).toBe("No servers running");
  });
});

describe("models in the app graph", () => {
  const container = (name: string): AppContainer => ({
    name,
    role: "main",
    sidecarOf: null,
    containerId: null,
    containerName: null,
    image: name,
    build: false,
    state: "running",
    health: null,
    healthcheck: false,
    exitCode: null,
    ports: [],
    networks: [],
    mounts: [],
  });
  const app = (models: AppModelInfo[], services = ["api", "ollama", "web"]): Pick<AppModel, "workloads" | "edges" | "models"> => ({
    workloads: services.map((s) => ({ name: s, replicas: 1, containers: [container(s)] })),
    edges: [{ from: "api", to: "web", kind: "dependsOn", condition: null }],
    models,
  });

  it("sits between the Ollama service that serves it and the services that use it", () => {
    const layout = layoutAppGraph(app([{ key: "chat", model: "ai/qwen3:0.6B-Q4_K_M", usedBy: ["api"], servedBy: { kind: "ollama", service: "ollama", name: "qwen3:0.6b" } }]));
    const x = (id: string) => layout.pos.get(id)!.x;
    expect(x("ollama")).toBeLessThan(x(modelNode("chat")));
    expect(x(modelNode("chat"))).toBeLessThan(x("api"));
    expect(x("api")).toBeLessThan(x("web"));
    expect(layout.serves).toEqual([{ from: "ollama", to: "model:chat" }]);
    expect(layout.uses).toEqual([{ from: "model:chat", to: "api" }]);
  });

  it("leads its users' column when Model Runner serves it, and changes nothing for apps without models", () => {
    const runner = layoutAppGraph(app([{ key: "llm", model: "ai/smollm2", usedBy: ["api", "web"], servedBy: { kind: "modelRunner" } }], ["api", "web"]));
    expect(runner.pos.get(modelNode("llm"))!.x).toBe(0);
    expect(runner.serves).toEqual([]);
    expect(runner.uses.map((e) => e.to)).toEqual(["api", "web"]);
    const plain = layoutAppGraph(app([], ["api", "web"]));
    expect([plain.models, plain.pos.get("api")!.x]).toEqual([[], 0]);
  });

  it("says who serves a model, or why nobody does yet", () => {
    const info = (servedBy?: AppModelInfo["servedBy"]): AppModelInfo => ({ key: "chat", model: "ai/qwen3:0.6B-Q4_K_M", usedBy: ["api"], servedBy });
    expect(servedByText(info({ kind: "ollama", service: "ollama", name: "qwen3:0.6b" }), true)).toBe("Ollama, as qwen3:0.6b");
    expect(servedByText(info({ kind: "modelRunner" }), true)).toBe("Docker Model Runner");
    expect(servedByText(info(), true)).toBe("Provided when the app starts");
    expect(servedByText(info(), false)).toBe("Local models is off");
  });
});
