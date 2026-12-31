import { CompletionContext, type CompletionResult } from "@codemirror/autocomplete";
import { EditorState } from "@codemirror/state";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { HubTag, Image, Registry, SearchHit, TagDetails } from "../lib/api";

const invoke = vi.fn(async (_cmd: string, _args?: Record<string, unknown>): Promise<unknown> => null);
vi.mock("@tauri-apps/api/core", () => ({ invoke: (cmd: string, args?: Record<string, unknown>) => invoke(cmd, args) }));

const { localSource, packageManager } = await import("../lib/dockerfileCompletion/local");
const { registrySource } = await import("../lib/dockerfileCompletion/registry");
const { pathSource, clearPathCache } = await import("../lib/dockerfileCompletion/paths");
const { modelOf, declsInScope, baseImageOf, Kind } = await import("../lib/dockerfileCompletion/model");
const { spotAt } = await import("../lib/dockerfileCompletion/spot");
const { variableAt, imageAt, scanLine } = await import("../lib/dockerfileCompletion/hover");
const { noticeText } = await import("../lib/dockerfileCompletion/ui");
const suggest = await import("../lib/imageSuggest");
const { queryClient } = await import("../lib/queryClient");

/** A document with `|` where the cursor is. */
function state(doc: string) {
  const pos = doc.indexOf("|");
  return { state: EditorState.create({ doc: doc.slice(0, pos) + doc.slice(pos + 1), selection: { anchor: pos } }), pos };
}

type Source = (c: CompletionContext) => CompletionResult | null | Promise<CompletionResult | null>;

async function complete(source: Source, doc: string, explicit = false): Promise<CompletionResult | null> {
  const { state: s, pos } = state(doc);
  return source(new CompletionContext(s, pos, explicit));
}

const labels = (r: CompletionResult | null) => r?.options.map((o) => o.label) ?? [];
const local = localSource({ engine: () => "docker" });

const image = (repository: string, tag: string, sizeBytes = 100_000_000): Image => ({ id: `${repository}:${tag}`, repository, tag, sizeBytes, createdAt: 1_790_000_000, containers: 0 });

beforeEach(() => {
  queryClient.clear();
  suggest.clearSuggestCache();
  clearPathCache();
  invoke.mockReset();
  invoke.mockImplementation(async () => null);
  queryClient.setQueryData(["docker", "images"], [image("node", "22-alpine"), image("docker.io/library/redis", "8"), image("contoso/api", "1.4")]);
  queryClient.setQueryData(["docker", "registries"], [
    { engine: "docker", server: "contoso.azurecr.io", username: "00000000", source: "az" },
    { engine: "docker", server: "ghcr.io", username: "Contoso-Dev", source: "gh" },
    { engine: "docker", server: "docker.io", username: "contosodev", source: "docker-config" },
  ] satisfies Registry[]);
});

afterEach(() => vi.useRealTimers());

describe("the document model", () => {
  const doc = [
    "# syntax=docker/dockerfile:1",
    "# escape=`",
    "ARG NODE_VERSION=22 DEBIAN",
    "FROM node:${NODE_VERSION}-alpine AS build",
    "ENV NODE_ENV=production `",
    "    PORT=8080",
    "RUN <<EOF",
    "FROM not-a-stage",
    "EOF",
    "ARG TARGETARCH",
    "FROM build AS test",
    "# a comment",
    "ENV CI=true",
    "FROM gcr.io/distroless/nodejs22-debian12",
  ].join("\n");
  const model = modelOf(EditorState.create({ doc }).doc);

  it("reads directives, the escape character, continuations and heredoc bodies", () => {
    expect(model.directives.map((d) => d.name)).toEqual(["syntax", "escape"]);
    expect(model.escape).toBe("`");
    expect(Array.from(model.kinds.slice(4, 9))).toEqual([Kind.Instruction, Kind.Continuation, Kind.Instruction, Kind.Heredoc, Kind.Heredoc]);
    expect(model.instructions.map((i) => i.keyword)).toEqual(["ARG", "FROM", "ENV", "RUN", "ARG", "FROM", "ENV", "FROM"]);
  });

  it("finds stages, what each starts from, and the variables a line can use", () => {
    expect(model.stages.map((s) => [s.name, s.base])).toEqual([
      ["build", "node:${NODE_VERSION}-alpine"],
      ["test", "build"],
      [null, "gcr.io/distroless/nodejs22-debian12"],
    ]);
    expect(baseImageOf(model, 1)).toBe("node:${NODE_VERSION}-alpine");
    // FROM lines see the ARGs before the first FROM; a stage sees its own ARGs and the ENV of the stages it builds on.
    expect(declsInScope(model, 4).map((d) => d.name)).toEqual(["DEBIAN", "NODE_VERSION"]);
    expect(declsInScope(model, 13).map((d) => d.name)).toEqual(["PORT", "NODE_ENV"]);
    expect(declsInScope(model, 14).map((d) => d.name)).toEqual(["DEBIAN", "NODE_VERSION"]);
  });
});

describe("completion at the start of a line", () => {
  it("offers instructions with what each does, and a multi-stage build in an empty file", async () => {
    const r = await complete(local, "F|");
    expect(labels(r)).toContain("FROM");
    expect(r!.options.find((o) => o.label === "FROM" && o.type === "keyword")!.apply).toBe("FROM ");
    expect(typeof r!.options.find((o) => o.label === "FROM")?.info).toBe("function");
    const skeleton = r!.options.find((o) => o.displayLabel === "FROM … AS build")!;
    expect(skeleton.boost).toBe(99);
    expect((await complete(local, "FROM node:22\nF|"))!.options.some((o) => o.displayLabel === "FROM … AS build")).toBe(false);
  });

  it("stays closed on a bare space unless asked", async () => {
    expect(labels(await complete(local, "FROM node\n|"))).toEqual([]);
    expect(labels(await complete(local, "FROM node\n|", true))).toContain("RUN");
  });

  it("offers a cache mount for the package manager the file uses, and a non-root user for the base", async () => {
    const npm = await complete(local, "FROM node:22\nRUN npm ci\nR|");
    expect(npm!.options.find((o) => o.displayLabel === "RUN --mount=type=cache")?.detail).toMatch(/npm/);
    expect(npm!.options.find((o) => o.displayLabel === "USER node")).toBeTruthy();
    const pip = await complete(local, "FROM python:3.13-slim\nR|");
    expect(pip!.options.find((o) => o.displayLabel === "RUN --mount=type=cache")?.detail).toMatch(/pip/);
    expect(pip!.options.find((o) => o.displayLabel === "USER app")).toBeTruthy();
    const dotnet = await complete(local, "FROM mcr.microsoft.com/dotnet/aspnet:9.0\nU|");
    expect(dotnet!.options.some((o) => o.displayLabel === "USER $APP_UID")).toBe(true);
    for (const shown of ["HEALTHCHECK … CMD", 'CMD ["…"]', 'ENTRYPOINT ["…"]']) expect(npm!.options.some((o) => o.displayLabel === shown)).toBe(true);
  });

  it("knows the package manager from the stage's RUN lines before its base image", () => {
    const model = (doc: string) => modelOf(EditorState.create({ doc }).doc);
    expect(packageManager(model("FROM node:22\nRUN pnpm install\n"), 2)).toBe("pnpm");
    expect(packageManager(model("FROM golang:1.25 AS build\nFROM alpine\n"), 2)).toBe("apk");
    expect(packageManager(model("FROM scratch\n"), 1)).toBeNull();
  });

  it("offers instructions after ONBUILD, without FROM or ONBUILD", async () => {
    const r = await complete(local, "FROM node\nONBUILD |");
    expect(labels(r)).toContain("RUN");
    expect(labels(r)).not.toContain("FROM");
    expect(labels(r)).not.toContain("ONBUILD");
  });
});

describe("parser directives", () => {
  it("offers directives on the first lines only", async () => {
    expect(labels(await complete(local, "# |"))).toEqual(["syntax=", "escape=", "check="]);
    expect(labels(await complete(local, "# syntax=docker/dockerfile:1\n# |"))).toContain("check=");
    expect(labels(await complete(local, "FROM node\n# |"))).toEqual([]);
    expect(labels(await complete(local, "# syntax=|"))).toEqual(["docker/dockerfile:1", "docker/dockerfile:1-labs"]);
    expect(labels(await complete(local, "# escape=|"))).toEqual(["`", "\\"]);
  });

  it("offers BuildKit's check names after skip=, without the ones already listed", async () => {
    const names = labels(await complete(local, "# check=skip=JSONArgsRecommended,|"));
    expect(names).toContain("UndefinedVar");
    expect(names).toContain("all");
    expect(names).not.toContain("JSONArgsRecommended");
    expect(labels(await complete(local, "# check=skip=all;|"))).toEqual(["skip=", "error=true"]);
    expect(labels(await complete(local, "# check=error=|"))).toEqual(["true", "false"]);
  });
});

describe("flags", () => {
  it("offers each instruction's flags once, before its arguments", async () => {
    expect(labels(await complete(local, "FROM --|"))).toEqual(["--platform="]);
    expect(labels(await complete(local, "COPY --|"))).toEqual(["--from=", "--chown=", "--chmod=", "--link", "--exclude=", "--parents"]);
    expect(labels(await complete(local, "ADD --|"))).toEqual(["--checksum=", "--keep-git-dir", "--chown=", "--chmod=", "--link", "--exclude="]);
    expect(labels(await complete(local, "RUN --mount=type=cache,target=/root/.npm --|"))).toEqual(["--mount=", "--network=", "--security="]);
    expect(labels(await complete(local, "HEALTHCHECK --interval=30s --|"))).toEqual(["--timeout=", "--start-period=", "--start-interval=", "--retries="]);
    expect(labels(await complete(local, "RUN npm --|"))).toEqual([]);
  });

  it("offers platforms, networks and security modes", async () => {
    expect(labels(await complete(local, "FROM --platform=|"))).toEqual(expect.arrayContaining(["$BUILDPLATFORM", "$TARGETPLATFORM", "linux/amd64", "linux/arm64"]));
    expect(labels(await complete(local, "RUN --network=|"))).toEqual(["default", "none", "host"]);
    expect(labels(await complete(local, "RUN --security=|"))).toEqual(["sandbox", "insecure"]);
  });

  it("offers --mount keys and values, with the cache folder of the package manager the file uses first", async () => {
    expect(labels(await complete(local, "RUN --mount=|"))).toEqual(expect.arrayContaining(["type=", "target=", "source=", "from=", "id=", "sharing=", "mode=", "uid=", "gid=", "required="]));
    expect(labels(await complete(local, "RUN --mount=type=|"))).toEqual(["cache", "bind", "secret", "ssh", "tmpfs"]);
    const cacheKeys = labels(await complete(local, "RUN --mount=type=cache,|"));
    expect(cacheKeys).toContain("sharing=");
    expect(cacheKeys).not.toContain("type=");
    expect(cacheKeys).not.toContain("required=");
    expect(labels(await complete(local, "RUN --mount=type=cache,sharing=|"))).toEqual(["locked", "shared", "private"]);
    expect(labels(await complete(local, "FROM python:3.13\nRUN --mount=type=cache,target=|"))[0]).toBe("/root/.cache/pip");
    expect(labels(await complete(local, "RUN --mount=type=bind,target=|"))).toEqual([]);
  });
});

describe("variables", () => {
  const doc = "ARG NODE_VERSION=22\nFROM node:$|\nARG APP\nENV PORT=8080\nRUN echo ${|";

  it("offers the ARG and ENV in scope, nearest first, then BuildKit's", async () => {
    const onFrom = await complete(local, "ARG NODE_VERSION=22\nFROM node:${|");
    expect(labels(onFrom)[0]).toBe("NODE_VERSION");
    expect(onFrom!.options[0].apply).toBe("NODE_VERSION}");
    expect(onFrom!.options.find((o) => o.label === "TARGETARCH")?.detail).toBe("BuildKit");
    const inStage = await complete(local, doc.replace("$|", "$"));
    expect(labels(inStage).slice(0, 2)).toEqual(["PORT", "APP"]);
    expect(labels(inStage)).not.toContain("NODE_VERSION");
    expect(inStage!.options.find((o) => o.label === "TARGETARCH")?.detail).toMatch(/ARG TARGETARCH/);
    expect(labels(inStage)).toContain("HTTP_PROXY");
  });

  it("leaves an escaped dollar sign alone", async () => {
    expect(spotAt(state("RUN echo \\$|").state, 10)?.kind).not.toBe("variable");
  });

  it("offers ARGs from before the first FROM to declare again in a stage", async () => {
    const r = await complete(local, "ARG NODE_VERSION=22\nFROM node\nARG |");
    expect(labels(r)[0]).toBe("NODE_VERSION");
    expect(labels(r)).toContain("TARGETPLATFORM");
  });
});

describe("images on FROM and --from", () => {
  it("offers stages above, then the engine's images, then official ones", async () => {
    const r = await complete(local, "FROM node:22 AS build\nFROM |", true);
    const names = labels(r);
    expect(names[0]).toBe("build");
    expect(names).toEqual(expect.arrayContaining(["node", "redis", "contoso/api", "alpine", "mcr.microsoft.com/dotnet/sdk", "scratch"]));
    expect(r!.options.find((o) => o.label === "contoso/api")?.detail).toBe("On this engine");
    const boosts = Object.fromEntries(r!.options.map((o) => [o.label, o.boost ?? 0]));
    expect(boosts.build).toBeGreaterThan(boosts["contoso/api"]);
    expect(boosts["contoso/api"]).toBeGreaterThan(boosts.alpine);
    expect(labels(await complete(local, "FROM node AS build\nFROM alpine\nCOPY --from=|", true))[0]).toBe("build");
    expect(labels(await complete(local, "FROM node AS deps\nRUN --mount=type=bind,from=|", true))).toContain("deps");
  });

  it("caps an answer at 50", async () => {
    queryClient.setQueryData(["docker", "images"], Array.from({ length: 120 }, (_, i) => image(`team/app-${i}`, "1")));
    expect((await complete(local, "FROM |", true))!.options.length).toBe(50);
    const typed = labels(await complete(local, "FROM app-11|", true));
    // Names that only hold the letters somewhere ("team/app-101") drop out when real matches exist.
    expect(typed).toEqual(["team/app-11", "team/app-110", "team/app-111", "team/app-112", "team/app-113", "team/app-114", "team/app-115", "team/app-116", "team/app-117", "team/app-118", "team/app-119"]);
    expect(labels(await complete(local, "FROM tmap1|", true))).toContain("team/app-1");
  });

  it("reads the engine's images once when the app hasn't", async () => {
    queryClient.removeQueries({ queryKey: ["docker", "images"] });
    invoke.mockImplementation(async (cmd) => (cmd === "images_list" ? [image("my/app", "dev")] : null));
    expect(labels(await complete(local, "FROM my|"))).toContain("my/app");
    expect(labels(await complete(local, "FROM my/|"))).toContain("my/app");
    expect(invoke.mock.calls.filter(([cmd]) => cmd === "images_list")).toHaveLength(1);
  });

  it("offers the engine's tags of an image, and AS after it", async () => {
    const r = await complete(local, "FROM node:|");
    expect(labels(r)).toEqual(["22-alpine"]);
    expect(r!.options[0].detail).toBe("On this engine");
    expect(labels(await complete(local, "FROM node:22 a|"))).toEqual(["AS"]);
    expect(labels(await complete(local, "FROM node:22 |"))).toEqual([]);
    expect(spotAt(state("FROM localhost:5000/app:|").state, 24)).toMatchObject({ kind: "tag", repository: "localhost:5000/app" });
    expect(spotAt(state("FROM localhost:50|").state, 17)).toMatchObject({ kind: "image" });
  });
});

describe("other arguments", () => {
  it("offers protocols, users for the base, shells for the base and signals", async () => {
    expect(labels(await complete(local, "EXPOSE 8080/|"))).toEqual(["tcp", "udp"]);
    expect(labels(await complete(local, "FROM node:22-alpine\nUSER |"))).toEqual(["node", "65532"]);
    expect(labels(await complete(local, "FROM gcr.io/distroless/static-debian12\nUSER |"))).toEqual(["nonroot", "65532"]);
    expect(labels(await complete(local, "FROM mcr.microsoft.com/windows/servercore:ltsc2022\nSHELL |"))[0]).toMatch(/^\["powershell"/);
    expect(labels(await complete(local, "FROM alpine\nSHELL |"))[0]).toBe('["/bin/sh", "-c"]');
    expect(labels(await complete(local, "STOPSIGNAL |"))).toContain("SIGQUIT");
    expect(labels(await complete(local, "HEALTHCHECK --interval=30s |"))).toEqual(["CMD", "NONE"]);
  });
});

describe("files in the build folder", () => {
  const paths = pathSource({ context: () => "C:\\src\\shop" });

  beforeEach(() => {
    invoke.mockImplementation(async (cmd, args) => {
      if (cmd !== "craft_context_paths") return null;
      return args?.dir === "src"
        ? { entries: [{ name: "index.ts", dir: false, ignored: false }], truncated: false }
        : {
            entries: [
              { name: "src", dir: true, ignored: false },
              { name: "node_modules", dir: true, ignored: true },
              { name: "package.json", dir: false, ignored: false },
            ],
            truncated: false,
          };
    });
  });

  it("lists one level at a time, marking what .dockerignore leaves out", async () => {
    const top = await complete(paths, "FROM node\nCOPY |");
    expect(labels(top)).toEqual(["src/", "node_modules/", "package.json"]);
    expect(top!.options[1].detail).toBe("Left out by .dockerignore");
    expect(top!.options[1].boost).toBeLessThan(top!.options[2].boost ?? 0);
    const inside = await complete(paths, "FROM node\nCOPY src/|");
    expect(labels(inside)).toEqual(["index.ts"]);
    expect(invoke).toHaveBeenCalledWith("craft_context_paths", { context: "C:\\src\\shop", dir: "src" });
  });

  it("lists nothing for --from, URLs, container paths and without a build folder", async () => {
    for (const doc of ["COPY --from=build |", "ADD https://example.com/a.tgz|", "COPY . /app/|", "COPY $HOME/|"]) expect(labels(await complete(paths, doc))).toEqual([]);
    expect(labels(await complete(pathSource({ context: () => null }), "COPY |"))).toEqual([]);
    expect(invoke).not.toHaveBeenCalled();
  });

  it("asks once for a folder while typing in it", async () => {
    await complete(paths, "COPY p|");
    await complete(paths, "COPY pa|");
    expect(invoke.mock.calls.filter(([cmd]) => cmd === "craft_context_paths")).toHaveLength(1);
  });
});

// ───────────── Registries ─────────────

const hub = (name: string, official = false, pulls = 1000): SearchHit => ({ name, description: `${name} images`, stars: null, pulls, official });
const tag = (name: string, updated: string | null, platforms = ["linux/amd64", "linux/arm64"]): HubTag => ({ name, updated, sizeBytes: 50_000_000, platforms });

function registry(enabled = true) {
  return registrySource({ engine: () => "docker", enabled: () => enabled, lastEdit: () => 0 });
}

describe("images, tags and digests from registries", () => {
  beforeEach(() => {
    invoke.mockImplementation(async (cmd, args) => {
      switch (cmd) {
        case "image_search":
          return args?.source === "mcr" ? [hub("mcr.microsoft.com/dotnet/sdk", true), hub("mcr.microsoft.com/dotnet/nightly/sdk")] : [hub("library/nginx", true, 1e10), hub("nginxinc/nginx-unprivileged", false, 1e9), hub("alpine", true)];
        case "image_tags":
          return [tag("latest", "2026-12-20T00:00:00Z"), tag("1.29", "2026-12-19T00:00:00Z"), tag("1.29-alpine", "2026-12-18T00:00:00Z"), tag("1.28", "2026-10-01T00:00:00Z"), tag("windowsservercore", "2026-12-01T00:00:00Z", ["windows/amd64"])];
        case "registry_tag_details":
          return { digest: "sha256:index", platform: "linux/amd64", platformDigest: "sha256:amd64", size: 70_000_000, created: null, reproducible: false, platforms: ["linux/amd64", "linux/arm64"] } satisfies TagDetails;
        case "registry_catalog":
          return ["contoso/api", "contoso/web", "tools/dotnet-dump"];
        case "ghcr_browse":
          return { packages: [hub("ghcr.io/contoso-dev/runtime")], unavailable: null, fix: null };
        default:
          return null;
      }
    });
  });

  it("searches Docker Hub for a name without a registry, leaving out what the local source offers", async () => {
    // `nginx` is in the built-in list, so the local source shows it and Docker Hub's copy is left out here.
    const r = await complete(registry(), "FROM ngi|");
    expect(labels(r)).toEqual(["nginxinc/nginx-unprivileged"]);
    expect(r!.options[0].detail).toBe("Docker Hub");
    expect(invoke).toHaveBeenCalledWith("image_search", { source: "hub", query: "ngi" });
    expect(labels(await complete(registry(), "FROM alp|"))).not.toContain("alpine");
  });

  it("sends a name only to the registry it's on", async () => {
    await complete(registry(), "FROM mcr.microsoft.com/dot|");
    expect(invoke).toHaveBeenCalledWith("image_search", { source: "mcr", query: "dot" });
    const signedIn = await complete(registry(), "FROM contoso.azurecr.io/|");
    expect(labels(signedIn)).toEqual(["contoso.azurecr.io/contoso/api", "contoso.azurecr.io/contoso/web", "contoso.azurecr.io/tools/dotnet-dump"]);
    expect(signedIn!.options[0].detail).toBe("Signed in");
    expect(labels(await complete(registry(), "FROM ghcr.io/contoso-dev/|"))).toEqual(["ghcr.io/contoso-dev/runtime"]);
    expect(invoke).toHaveBeenCalledWith("ghcr_browse", { owner: "contoso-dev" });
    expect(labels(await complete(registry(), "FROM registry.example.com/|"))).toEqual([]);
    expect(invoke.mock.calls.map(([cmd]) => cmd)).toEqual(["image_search", "registry_catalog", "ghcr_browse"]);
  });

  it("offers signed-in registries' hosts as the start of a name", async () => {
    const r = await complete(registry(), "FROM con|");
    expect(labels(r)).toContain("contoso.azurecr.io/");
    expect(labels(await complete(registry(), "FROM gh|"))).toContain("ghcr.io/contoso-dev/");
  });

  it("lists tags for this computer's platform first, then by variant, newest version first", async () => {
    const r = await complete(registry(), "FROM nginx:|");
    expect(labels(r)).toEqual(["latest", "1.29", "1.28", "1.29-alpine", "windowsservercore"]);
    expect(r!.options[0].detail).toMatch(/·/);
    expect(labels(await complete(registry(), "FROM nginx:1.29|"))).toEqual(["1.29", "1.29-alpine"]);
    expect(invoke.mock.calls.filter(([cmd]) => cmd === "image_tags")).toHaveLength(1);
  });

  it("leaves out tags the engine has, which the local source shows", async () => {
    invoke.mockImplementation(async (cmd) => (cmd === "image_tags" ? [tag("22-alpine", null), tag("22", null)] : null));
    expect(labels(await complete(registry(), "FROM node:|"))).toEqual(["22"]);
  });

  it("offers the digest of the tag typed before @, or of latest", async () => {
    const r = await complete(registry(), "FROM nginx:1.29@|");
    expect(labels(r)).toEqual(["sha256:index", "sha256:amd64"]);
    expect(invoke).toHaveBeenCalledWith("registry_tag_details", { reference: "nginx:1.29" });
    await complete(registry(), "FROM redis@|");
    expect(invoke).toHaveBeenCalledWith("registry_tag_details", { reference: "redis:latest" });
  });

  it("asks no registry with the setting off", async () => {
    for (const doc of ["FROM ngi|", "FROM nginx:|", "FROM nginx:1.29@|", "FROM contoso.azurecr.io/|"]) expect(labels(await complete(registry(false), doc))).toEqual([]);
    expect(invoke).not.toHaveBeenCalled();
  });

  it("keeps an answer for 10 minutes by source and text", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    await complete(registry(), "FROM ngi|");
    await complete(registry(), "FROM ngi|");
    expect(invoke.mock.calls.filter(([cmd]) => cmd === "image_search")).toHaveLength(1);
    vi.setSystemTime(Date.now() + suggest.CACHE_MS + 1);
    await complete(registry(), "FROM ngi|");
    expect(invoke.mock.calls.filter(([cmd]) => cmd === "image_search")).toHaveLength(2);
  });

  it("says once in the footer when a registry can't be reached, and doesn't ask it again for a minute", async () => {
    invoke.mockImplementation(async (cmd) => {
      if (cmd === "image_search") throw { code: "command", message: "Couldn't reach Docker Hub.", detail: null };
      return null;
    });
    expect(labels(await complete(registry(), "FROM ngi|"))).toEqual([]);
    expect(labels(await complete(registry(), "FROM ngin|"))).toEqual([]);
    expect(invoke.mock.calls.filter(([cmd]) => cmd === "image_search")).toHaveLength(1);
    expect(suggest.cachedImages(suggest.registryPlan("nginx", []))?.failed).toEqual(["Docker Hub"]);
    expect(noticeText({ pending: [], failed: ["Docker Hub"] })).toBe("Docker Hub couldn't be reached or refused, so it adds nothing here.");
    expect(noticeText({ pending: [], failed: ["Docker Hub", "GitHub"] })).toBe("Docker Hub and GitHub couldn't be reached or refused, so they add nothing here.");
    expect(noticeText({ pending: ["Quay"], failed: [] })).toBe("Asking Quay…");
  });
});

describe("waiting and cancelling", () => {
  it("waits 150 ms after the last keystroke, and a keystroke meanwhile cancels the request", async () => {
    vi.useFakeTimers();
    const abort = new AbortController();
    const waited = suggest.quiet(Date.now(), abort.signal);
    vi.advanceTimersByTime(100);
    abort.abort();
    expect(await waited).toBe(false);
    const done = suggest.quiet(Date.now());
    vi.advanceTimersByTime(suggest.QUIET_MS);
    expect(await done).toBe(true);
    expect(await suggest.quiet(Date.now() - 1_000)).toBe(true);
  });

  it("asks one thing at a time per registry, and drops a request that's cancelled while it waits its turn", async () => {
    let release!: () => void;
    const asked: string[] = [];
    const first = suggest.lookup("hub", "no", () => {
      asked.push("no");
      return new Promise<string[]>((r) => (release = () => r(["node"])));
    });
    const stale = new AbortController();
    const second = suggest.lookup("hub", "nod", () => (asked.push("nod"), Promise.resolve(["node"])), stale.signal);
    const third = suggest.lookup("hub", "node", () => (asked.push("node"), Promise.resolve(["node"])));
    const other = suggest.lookup("quay", "node", () => (asked.push("quay"), Promise.resolve([])));
    await other;
    expect(asked).toEqual(["no", "quay"]);
    stale.abort();
    release();
    expect(await first).toEqual({ ok: true, value: ["node"] });
    expect(await second).toBeNull();
    expect(await third).toEqual({ ok: true, value: ["node"] });
    expect(asked).toEqual(["no", "quay", "node"]);
  });

  it("returns null for a completion cancelled before registries were asked", async () => {
    invoke.mockImplementation(async () => [hub("nginx", true)]);
    const source = registrySource({ engine: () => "docker", enabled: () => true, lastEdit: () => Date.now() });
    const { state: s, pos } = state("FROM ngi|");
    const context = new CompletionContext(s, pos, false);
    const pending = source(context) as Promise<CompletionResult | null>;
    // CodeMirror aborts a running query when the document changes.
    (context as unknown as { abortListeners: (() => void)[] }).abortListeners.forEach((f) => f());
    (context as unknown as { abortListeners: null }).abortListeners = null;
    expect(await pending).toBeNull();
    expect(invoke).not.toHaveBeenCalled();
  });
});

describe("tag order", () => {
  it("sorts versions as versions and keeps each variant together", () => {
    const names = (list: string[]) => suggest.sortTags(list.map((name) => ({ name, updated: null }))).map((t) => t.name);
    expect(names(["20", "22.11.0", "lts", "22", "9", "22.11", "22-alpine3.20", "22-alpine", "latest", "20-slim"])).toEqual(["latest", "lts", "22", "22.11", "22.11.0", "20", "9", "22-alpine", "22-alpine3.20", "20-slim"]);
    // A variant pushed more recently comes before one that wasn't.
    const dated = suggest.sortTags([
      { name: "22-alpine", updated: "2026-01-01T00:00:00Z" },
      { name: "22-slim", updated: "2026-12-01T00:00:00Z" },
      { name: "22", updated: "2025-01-01T00:00:00Z" },
    ]);
    expect(dated.map((t) => t.name)).toEqual(["22", "22-slim", "22-alpine"]);
    expect(suggest.tagParts("8.0-nanoserver-ltsc2022")).toEqual({ version: [8, 0], group: "nanoserver-ltsc", channel: false });
    expect(suggest.tagParts("stable-alpine")).toEqual({ version: null, group: "alpine", channel: true });
  });

  it("puts this computer's platform first", () => {
    const sorted = suggest.sortTags([
      { name: "ltsc2022", updated: "2026-12-20T00:00:00Z", native: false },
      { name: "1.0", updated: "2026-01-01T00:00:00Z", native: true },
    ]);
    expect(sorted.map((t) => t.name)).toEqual(["1.0", "ltsc2022"]);
    expect(suggest.runsOn(["linux/arm64/v8"], "linux/arm64")).toBe(true);
    expect(suggest.runsOn([], "linux/amd64")).toBe(true);
    expect(suggest.runsOn(["windows/amd64"], "linux/amd64")).toBe(false);
  });
});

describe("references", () => {
  it("splits hosts, ports, tags and digests", () => {
    expect(suggest.parseReference("localhost:5000/app:1@sha256:abc")).toEqual({ host: "localhost:5000", path: "app", tag: "1", digest: "sha256:abc" });
    expect(suggest.parseReference("node:22")).toEqual({ host: null, path: "node", tag: "22", digest: null });
    expect(suggest.parseReference("bitnami/redis")).toEqual({ host: null, path: "bitnami/redis", tag: null, digest: null });
    expect(suggest.shortName("docker.io/library/node")).toBe("node");
    expect(suggest.sameImage("node", "docker.io/library/node:latest")).toBe(true);
    expect(suggest.sameImage("node:22", "node:20")).toBe(false);
  });
});

describe("hovers", () => {
  it("finds the image on a FROM line and the variable under the pointer", () => {
    const doc = "FROM --platform=$BUILDPLATFORM node:22-alpine AS build\nRUN echo ${NODE_ENV:-dev} $HOME";
    const s = EditorState.create({ doc });
    expect(imageAt({ state: s }, 40)).toMatchObject({ text: "node:22-alpine", from: 31, to: 45 });
    expect(imageAt({ state: s }, 3)).toBeNull();
    expect(imageAt({ state: s }, 60)).toBeNull();
    expect(variableAt("RUN echo ${NODE_ENV:-dev} $HOME", 12, "\\")).toEqual({ name: "NODE_ENV", from: 9, to: 25 });
    expect(variableAt("RUN echo ${NODE_ENV:-dev} $HOME", 28, "\\")).toEqual({ name: "HOME", from: 26, to: 31 });
    expect(variableAt("RUN echo \\$HOME", 12, "\\")).toBeNull();
  });

  it("puts the latest scan's counts in a sentence", () => {
    const report = { image: "node:22", imageId: null, engine: "docker" as const, scanner: "trivy" as const, scannerVersion: null, scannedMs: Date.now() - 3_600_000, summary: { critical: 1, high: 3, medium: 0, low: 2, unknown: 0, fixable: 2 }, vulnerabilities: [], scanners: [] };
    expect(scanLine(report)).toMatch(/^1 critical, 3 high and 2 low, scanned /);
    expect(scanLine({ ...report, summary: { critical: 0, high: 0, medium: 0, low: 0, unknown: 0, fixable: 0 } })).toMatch(/^Nothing known, scanned /);
  });
});
