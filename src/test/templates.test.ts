import { describe, expect, it } from "vitest";
import type { Container } from "../lib/api";
import {
  applyEvent,
  groupTemplates,
  launchState,
  nameProblem,
  portProblem,
  readFilters,
  shownStatus,
  stepLine,
  takenProblem,
  viewTemplates,
  writeFilters,
  type Catalog,
  type Flight,
  type Template,
  type TemplateFilters,
} from "../lib/templates";

const template = (over: Partial<Template>): Template =>
  ({
    id: "postgres",
    name: "PostgreSQL",
    category: "databases",
    icon: "database",
    summary: "Relational database",
    description: "PostgreSQL 18 on Alpine Linux.",
    kind: "container",
    images: ["postgres:18.7-alpine"],
    platforms: ["linux/amd64", "linux/arm64"],
    platformsText: "x64 and Arm",
    size: 123_013_779,
    memory: null,
    auth: true,
    values: [],
    ports: [],
    volumes: ["data"],
    web: false,
    accept: false,
    licenses: [],
    docs: "https://hub.docker.com/_/postgres",
    support: "available",
    ...over,
  }) as Template;

const container = (over: Partial<Container>): Container => ({
  id: "c0ffee",
  name: "postgres",
  image: "postgres:18.7-alpine",
  command: null,
  state: "running",
  health: null,
  status: "Up 2 minutes",
  createdAt: null,
  ports: [],
  composeProject: null,
  composeService: null,
  networks: [],
  ...over,
});

describe("launch names", () => {
  it("takes what the backend takes", () => {
    for (const ok of ["postgres", "postgres-2", "a", "9lives", "x".repeat(40)]) expect(nameProblem(ok), ok).toBeNull();
    for (const bad of ["", "Postgres", "-db", "db-", "my db", "db_1", "x".repeat(41), "dé"]) expect(nameProblem(bad), bad).not.toBeNull();
  });

  it("says when a name or one of its volumes is already here", () => {
    const plan = { taken: ["postgres"], takenVolumes: ["postgres-2-data", "kafka-ui_data"] };
    expect(takenProblem(template({}), plan, "postgres")).toMatch(/already a container or app/);
    expect(takenProblem(template({}), plan, "postgres-2")).toMatch(/A volume named postgres-2-data is already here/);
    expect(takenProblem(template({}), plan, "postgres-3")).toBeNull();
    // A stack's volumes are named the way Compose names them.
    expect(takenProblem(template({ id: "kafka-ui", kind: "stack", volumes: ["data"] }), plan, "kafka-ui")).toMatch(/kafka-ui_data/);
    expect(takenProblem(template({ volumes: [] }), plan, "postgres-2")).toBeNull();
  });
});

describe("ports typed into the Launch dialog", () => {
  it("wants a free-looking port above the system range, once", () => {
    expect(portProblem("5433", [5050])).toBeNull();
    expect(portProblem("", [])).toBeNull();
    expect(portProblem("54a", [])).toBe("Enter a port number, or leave it empty for any free port.");
    expect(portProblem("80", [])).toBe("Use a port from 1024 to 65535.");
    expect(portProblem("70000", [])).toBe("Use a port from 1024 to 65535.");
    expect(portProblem("5050", [5050])).toBe("Port 5050 is used twice.");
  });
});

describe("the catalog as the page lists it", () => {
  const catalog: Catalog = {
    arch: "amd64",
    categories: [
      { id: "databases", name: "Databases" },
      { id: "messaging", name: "Messaging" },
      { id: "cloud", name: "Cloud emulators" },
    ],
    templates: [
      template({}),
      template({ id: "valkey", name: "Valkey", summary: "Key-value store and cache", description: "Valkey 9.2, which Redis clients work with.", images: ["valkey/valkey:9.2.2-alpine"] }),
      template({ id: "azurite", name: "Azurite", category: "cloud", summary: "Azure Storage emulator", description: "Blob, queue and table storage.", images: ["mcr.microsoft.com/azure-storage/azurite:3.35.0"] }),
    ],
  };

  it("keeps the catalog's category order and leaves out empty categories", () => {
    expect(groupTemplates(catalog, "").map((g) => [g.name, g.templates.map((t) => t.id)])).toEqual([
      ["Databases", ["postgres", "valkey"]],
      ["Cloud emulators", ["azurite"]],
    ]);
  });

  it("matches every word against the name, summary, category and images", () => {
    expect(groupTemplates(catalog, "cache").flatMap((g) => g.templates.map((t) => t.id))).toEqual(["valkey"]);
    expect(groupTemplates(catalog, "EMULATORS").flatMap((g) => g.templates.map((t) => t.id))).toEqual(["azurite"]);
    expect(groupTemplates(catalog, "mcr.microsoft.com azure").flatMap((g) => g.templates.map((t) => t.id))).toEqual(["azurite"]);
    expect(groupTemplates(catalog, "postgres cache")).toEqual([]);
  });
});

describe("the Templates page's filters", () => {
  const catalog: Catalog = {
    arch: "amd64",
    categories: [
      { id: "databases", name: "Databases" },
      { id: "messaging", name: "Messaging" },
      { id: "stacks", name: "Stacks" },
    ],
    templates: [
      template({}),
      template({ id: "valkey", name: "Valkey", size: 22_220_655 }),
      template({ id: "sqlserver", name: "SQL Server", size: 477_580_600, accept: true }),
      template({ id: "kafka", name: "Apache Kafka", category: "messaging", auth: false, size: null }),
      template({ id: "rabbitmq", name: "RabbitMQ", category: "messaging", web: true, size: 94_988_591 }),
      template({ id: "pgadmin", name: "PostgreSQL with pgAdmin", category: "stacks", kind: "stack", web: true, size: 288_861_539 }),
      template({ id: "kafka-ui", name: "Kafka with a UI", category: "stacks", kind: "stack", web: true, auth: false, size: 456_928_101 }),
    ],
  };
  const filters = (over: Partial<TemplateFilters> = {}): TemplateFilters => ({ query: "", kind: "all", category: null, traits: [], sort: "category", ...over });
  const ids = (f: Partial<TemplateFilters>, launched: string[] = []) => viewTemplates(catalog, filters(f), new Set(launched)).shown.map((t) => t.id);
  const counts = (f: Partial<TemplateFilters>, launched: string[] = []) => viewTemplates(catalog, filters(f), new Set(launched)).counts;

  it("narrows by kind, category and each filter, together with the text", () => {
    expect(ids({ kind: "stack" })).toEqual(["pgadmin", "kafka-ui"]);
    expect(ids({ kind: "container", category: "messaging" })).toEqual(["kafka", "rabbitmq"]);
    expect(ids({ traits: ["web", "no-license"], kind: "stack" })).toEqual(["pgadmin", "kafka-ui"]);
    expect(ids({ traits: ["no-sign-in"] })).toEqual(["kafka", "kafka-ui"]);
    expect(ids({ traits: ["no-license"], category: "databases" })).toEqual(["postgres", "valkey"]);
    expect(ids({ traits: ["launched"] }, ["valkey", "kafka-ui"])).toEqual(["valkey", "kafka-ui"]);
    expect(ids({ query: "kafka", traits: ["web"] })).toEqual(["kafka-ui"]);
    expect(ids({ kind: "stack", category: "databases" })).toEqual([]);
  });

  it("counts each choice with the other filters as they are, down to 0", () => {
    const stacks = counts({ kind: "stack" });
    // The categories ignore the category picked, and follow the kind.
    expect(stacks.categories).toEqual({ databases: 0, messaging: 0, stacks: 2 });
    expect(stacks.everyCategory).toBe(2);
    // The kinds ignore the kind picked, and follow the rest.
    expect(stacks.kinds).toEqual({ all: 7, container: 5, stack: 2 });
    expect(stacks.traits).toEqual({ "runs-here": 2, web: 2, "no-sign-in": 1, "no-license": 2, launched: 0 });
    // A filter that's on counts what's shown; one that's off, what turning it on would leave.
    const web = counts({ traits: ["web"] });
    expect(web.traits.web).toBe(3);
    expect(web.traits["no-sign-in"]).toBe(1);
    expect(web.categories).toEqual({ databases: 0, messaging: 1, stacks: 2 });
    expect(counts({ query: "kafka" }).kinds).toEqual({ all: 2, container: 1, stack: 1 });
  });

  it("sorts by name, or by download size with the unknown sizes last, as one list", () => {
    const byName = viewTemplates(catalog, filters({ sort: "name" }), new Set());
    expect(byName.groups).toBeNull();
    expect(byName.shown.map((t) => t.name)).toEqual(["Apache Kafka", "Kafka with a UI", "PostgreSQL", "PostgreSQL with pgAdmin", "RabbitMQ", "SQL Server", "Valkey"]);
    expect(ids({ sort: "size" })).toEqual(["valkey", "rabbitmq", "postgres", "pgadmin", "kafka-ui", "sqlserver", "kafka"]);
    const byCategory = viewTemplates(catalog, filters({ traits: ["web"] }), new Set());
    expect(byCategory.groups?.map((g) => [g.name, g.templates.map((t) => t.id)])).toEqual([
      ["Messaging", ["rabbitmq"]],
      ["Stacks", ["pgadmin", "kafka-ui"]],
    ]);
  });

  it("reads the URL, taking what it doesn't know as the default", () => {
    expect(readFilters(new URLSearchParams("kind=stack&category=databases&has=web,no-license&sort=size&q=pg"), catalog)).toEqual({
      query: "pg",
      kind: "stack",
      category: "databases",
      traits: ["web", "no-license"],
      sort: "size",
    });
    expect(readFilters(new URLSearchParams("kind=vm&category=games&has=web,shiny&sort=stars"), catalog)).toEqual(filters({ traits: ["web"] }));
    expect(readFilters(new URLSearchParams(""), catalog)).toEqual(filters());
  });

  it("starts with Runs on This Computer on when anything can't run here, until the URL says otherwise", () => {
    const arm: Catalog = { ...catalog, templates: catalog.templates.map((t) => (t.id === "sqlserver" ? ({ ...t, support: "unsupported", reason: "x64 only" } as Template) : t)) };
    expect(readFilters(new URLSearchParams(""), arm).traits).toEqual(["runs-here"]);
    expect(viewTemplates(arm, readFilters(new URLSearchParams(""), arm), new Set()).shown.map((t) => t.id)).not.toContain("sqlserver");
    expect(readFilters(new URLSearchParams("has="), arm).traits).toEqual([]);
    const off = new URLSearchParams("");
    writeFilters(off, { traits: [] }, arm);
    expect(off.toString()).toBe("has=");
    writeFilters(off, { traits: ["runs-here"] }, arm);
    expect(off.toString()).toBe("");
  });

  it("writes only what isn't the default, and reads back what it wrote", () => {
    const params = new URLSearchParams("q=pg&launch=postgres");
    writeFilters(params, { kind: "stack", category: "stacks", traits: ["no-license", "web"], sort: "size" }, catalog);
    expect(Object.fromEntries(params)).toEqual({ q: "pg", launch: "postgres", kind: "stack", category: "stacks", has: "web,no-license", sort: "size" });
    expect(readFilters(params, catalog)).toEqual({ query: "pg", kind: "stack", category: "stacks", traits: ["web", "no-license"], sort: "size" });
    writeFilters(params, { kind: "all", category: null, traits: [], sort: "category" }, catalog);
    expect(params.toString()).toBe("q=pg&launch=postgres");
  });
});

describe("a launch's lamp", () => {
  const single = { kind: "container" as const, name: "postgres", containerId: "c0ffee1234" };
  const app = { kind: "app" as const, name: "kafka-ui", containerId: null };

  it("follows its container, found by id or name", () => {
    expect(launchState(single, [container({ id: "c0ffee1234abcd", health: "healthy" })])).toBe("healthy");
    expect(launchState(single, [container({ id: "other", name: "postgres" })])).toBe("running");
    expect(launchState(single, [container({ health: "starting" })])).toBe("starting");
    expect(launchState(single, [container({ state: "exited" })])).toBe("stopped");
    expect(launchState(single, [container({ name: "postgres-2", id: "beef" })])).toBe("gone");
  });

  it("reads an app from all of its containers", () => {
    const kafka = container({ id: "k1", name: "kafka-ui-kafka-1", composeProject: "kafka-ui", health: "healthy" });
    const ui = container({ id: "k2", name: "kafka-ui-ui-1", composeProject: "kafka-ui" });
    expect(launchState(app, [kafka, ui])).toBe("running");
    expect(launchState(app, [kafka, { ...ui, state: "exited" }])).toBe("partial");
    expect(launchState(app, [{ ...kafka, health: "unhealthy" }, ui])).toBe("unhealthy");
    expect(launchState(app, [])).toBe("gone");
  });
});

describe("following a launch", () => {
  const flight = (over: Partial<Flight> = {}): Flight => ({
    key: "k",
    jobId: "j",
    engine: "docker",
    template: "postgres",
    name: "postgres",
    steps: [],
    pulls: {},
    log: [],
    status: "running",
    error: null,
    launch: null,
    startedAt: 0,
    watched: 0,
    ...over,
  });

  it("lists its steps, then updates each as it goes", () => {
    let f = flight();
    const apply = (event: Parameters<typeof applyEvent>[1]) => (f = { ...f, ...applyEvent(f, event) });
    apply({ kind: "steps", steps: [{ id: "pull", title: "Download postgres:18.7-alpine" }, { id: "start", title: "Start postgres" }] });
    expect(f.steps.map((s) => s.status)).toEqual(["waiting", "waiting"]);
    apply({ kind: "step", id: "pull", status: "running", summary: null, elapsedMs: null });
    apply({ kind: "pull", step: "pull", progress: { layers: [{ id: "a", phase: "downloading", currentBytes: 5, totalBytes: 10 }], message: null } });
    expect(f.pulls.pull.layers[0].currentBytes).toBe(5);
    apply({ kind: "step", id: "pull", status: "done", summary: null, elapsedMs: 8200 });
    apply({ kind: "step", id: "start", status: "running", summary: null, elapsedMs: null });
    apply({ kind: "log", line: " Container kafka-ui-kafka-1  Started" });
    expect(f.steps[1].last).toBe("Container kafka-ui-kafka-1  Started");
    expect(f.steps[0].last).toBeUndefined();
    expect(stepLine(f.steps[0])).toBe("Download postgres:18.7-alpine (8.2 s)");
    expect(stepLine(f.steps[1])).toBeNull();
  });

  it("keeps the last 200 lines of output", () => {
    let f = flight();
    for (let i = 0; i < 250; i++) f = { ...f, ...applyEvent(f, { kind: "log", line: `line ${i}` }) };
    expect(f.log).toHaveLength(200);
    expect(f.log[0]).toBe("line 50");
  });

  it("shows a step cut short by a failure or a cancel for what it was", () => {
    const running = { status: "running" as const };
    const waiting = { status: "waiting" as const };
    expect(shownStatus(running, { status: "running" })).toBe("running");
    expect(shownStatus(running, { status: "failed" })).toBe("failed");
    expect(shownStatus(running, { status: "cancelled" })).toBe("cancelled");
    expect(shownStatus(waiting, { status: "failed" })).toBe("skipped");
    expect(shownStatus({ status: "done" }, { status: "cancelled" })).toBe("done");
  });
});
