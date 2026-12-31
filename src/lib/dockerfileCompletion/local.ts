/**
 * Completion that answers from the file and what the app already holds: instructions and snippets,
 * parser directives and BuildKit's check names, flags and their values, `--mount` keys and values,
 * variables in scope, stages, the engine's images and tags, the built-in list of images, and the
 * values USER, SHELL, STOPSIGNAL, EXPOSE and HEALTHCHECK take. It answers at once, except the
 * first time it needs the engine's images and the app hasn't read them yet.
 */
import { snippetCompletion, type Completion, type CompletionContext, type CompletionResult } from "@codemirror/autocomplete";
import type { EngineKind, Image } from "../api";
import { INSTRUCTIONS } from "../dockerfileDocs";
import { t } from "../i18n";
import { builtInImages, engineImages, engineImagesNow, localImages, localTags, matchTags, rankImages, type ImageSuggestion } from "../imageSuggest";
import { baseImageOf, declsInScope, modelOf, stageAt, type DocModel } from "./model";
import { live, type Sync } from "./live";
import { spotAt, type Spot } from "./spot";
import { imageOption, info, reopen, tagOption } from "./ui";
import {
  CACHE_TARGETS,
  CHECK_OPTIONS,
  CHECKS,
  DECLARE_FIRST,
  DIRECTIVES,
  FLAGS,
  flagValues,
  KEYWORDS,
  MOUNT_KEYS,
  mountValues,
  OPENS_AGAIN,
  PREDEFINED_ARGS,
  shells,
  SIGNALS,
  SYNTAXES,
  usersFor,
  type Word,
} from "./vocab";

export interface LocalDeps {
  engine: () => EngineKind | null;
}

/** Spots that wait for something typed before they open on their own: a bare space shouldn't open a list. */
const NEEDS_TEXT = new Set<Spot["kind"]>(["keyword", "as"]);

const IDENT = /^[\w-]*$/;

function words(list: Word[], from: number, opts: { apply?: (w: Word) => string; validFor?: RegExp; detail?: string; reopen?: boolean; inline?: boolean } = {}): CompletionResult {
  return {
    from,
    validFor: opts.validFor,
    options: list.map((w, i) => {
      const about = w.about();
      // The list's own order (most likely first) holds among suggestions that match equally well.
      const option: Completion = {
        label: w.name,
        type: "constant",
        detail: opts.inline ? about || undefined : opts.detail,
        info: !opts.inline && about ? about : undefined,
        apply: opts.apply?.(w),
        sortText: String(i).padStart(3, "0"),
      };
      if (opts.reopen) reopen.add(option);
      return option;
    }),
  };
}

// ───────────── Snippets ─────────────

type Manager = "npm" | "yarn" | "pnpm" | "pip" | "apt" | "apk" | "go" | "nuget" | "cargo" | "maven" | "gradle" | "gem" | "composer";

const USES: [RegExp, Manager][] = [
  [/\bpnpm\b/, "pnpm"],
  [/\byarn\b/, "yarn"],
  [/\bnpm (?:ci|install|i)\b/, "npm"],
  [/\bpip3? install\b/, "pip"],
  [/\bapt(?:-get)? (?:update|install)\b/, "apt"],
  [/\bapk add\b/, "apk"],
  [/\bgo (?:build|mod|install)\b/, "go"],
  [/\bdotnet (?:restore|publish|build)\b/, "nuget"],
  [/\bcargo (?:build|fetch|install)\b/, "cargo"],
  [/\bmvnw?\b/, "maven"],
  [/\bgradlew?\b/, "gradle"],
  [/\bbundle install\b/, "gem"],
  [/\bcomposer install\b/, "composer"],
];

const BASES: [RegExp, Manager][] = [
  [/(?:^|\/)node(?:[:@]|$)/, "npm"],
  [/python/, "pip"],
  [/(?:^|\/)golang|(?:^|\/)go(?:[:@]|$)/, "go"],
  [/dotnet\/sdk/, "nuget"],
  [/(?:^|\/)rust(?:[:@]|$)/, "cargo"],
  [/(?:^|\/)maven/, "maven"],
  [/(?:^|\/)gradle/, "gradle"],
  [/(?:^|\/)ruby/, "gem"],
  [/(?:^|\/)(?:composer|php)/, "composer"],
  [/alpine/, "apk"],
  [/debian|ubuntu|bookworm|trixie|jammy|noble/, "apt"],
];

// i18n-ignore-start: package managers' own names
const CACHE_RUN: Record<Manager, { tool: string; template: (esc: string) => string }> = {
  npm: { tool: "npm", template: () => "RUN --mount=type=cache,target=/root/.npm npm ci" },
  yarn: { tool: "Yarn", template: () => "RUN --mount=type=cache,target=/usr/local/share/.cache/yarn yarn install --frozen-lockfile" },
  pnpm: { tool: "pnpm", template: () => "RUN --mount=type=cache,target=/root/.local/share/pnpm/store pnpm install --frozen-lockfile" },
  pip: { tool: "pip", template: () => "RUN --mount=type=cache,target=/root/.cache/pip pip install -r requirements.txt" },
  apt: {
    tool: "apt",
    template: (esc) =>
      `RUN --mount=type=cache,target=/var/cache/apt,sharing=locked ${esc}\n\t--mount=type=cache,target=/var/lib/apt,sharing=locked ${esc}\n\tapt-get update && apt-get install -y --no-install-recommends \${packages}`,
  },
  apk: { tool: "apk", template: () => "RUN --mount=type=cache,target=/etc/apk/cache apk add ${packages}" },
  go: { tool: "Go", template: (esc) => `RUN --mount=type=cache,target=/go/pkg/mod ${esc}\n\t--mount=type=cache,target=/root/.cache/go-build ${esc}\n\tgo build -o /out/\${app} .` },
  nuget: { tool: "NuGet", template: () => "RUN --mount=type=cache,id=nuget,target=/root/.nuget/packages dotnet restore" },
  cargo: { tool: "Cargo", template: () => "RUN --mount=type=cache,target=/usr/local/cargo/registry cargo build --release" },
  maven: { tool: "Maven", template: () => "RUN --mount=type=cache,target=/root/.m2 mvn -B package" },
  gradle: { tool: "Gradle", template: () => "RUN --mount=type=cache,target=/root/.gradle gradle build" },
  gem: { tool: "Bundler", template: () => "RUN --mount=type=cache,target=/root/.gem bundle install" },
  composer: { tool: "Composer", template: () => "RUN --mount=type=cache,target=/tmp/cache composer install" },
};
// i18n-ignore-end

/** The package manager the stage at `line` uses: from its own RUN lines, then its base image, then the rest of the file's RUN lines. */
export function packageManager(model: DocModel, line: number): Manager | null {
  const stage = stageAt(model, line);
  const runs = model.instructions.filter((i) => i.keyword === "RUN");
  const used = (scope: typeof runs) => {
    for (const run of scope) for (const [re, manager] of USES) if (re.test(run.args)) return manager;
    return null;
  };
  const base = (stage >= 0 ? baseImageOf(model, stage) : null)?.toLowerCase() ?? "";
  const fromBase = () => {
    for (const [re, manager] of BASES) if (re.test(base)) return manager;
    return null;
  };
  return used(runs.filter((i) => i.stage === stage)) ?? fromBase() ?? used(runs);
}

/** The instruction that makes a stage run as a user that isn't root, for its base image. */
function nonRootUser(base: string | null): string {
  const b = (base ?? "").toLowerCase();
  if (b === "scratch") return "USER 65532:65532";
  if (/(?:^|\/)node(?:[:@]|$)/.test(b)) return "USER node";
  if (b.startsWith("gcr.io/distroless/") || b.startsWith("cgr.dev/chainguard/")) return "USER nonroot";
  if (b.startsWith("mcr.microsoft.com/dotnet/")) return "USER $APP_UID";
  if (b.includes("alpine")) return "RUN addgroup -S ${app} && adduser -S ${app} -G ${app}\nUSER ${app}";
  return "RUN groupadd --system ${app} && useradd --system --gid ${app} --create-home ${app}\nUSER ${app}";
}

const MULTI_STAGE = `# syntax=docker/dockerfile:1

FROM \${image} AS build
WORKDIR /src
COPY . .
RUN \${build}

FROM \${runtime}
WORKDIR /app
COPY --from=build /src/\${output} .
CMD ["\${command}"]
`;

function snippets(model: DocModel, line: number, empty: boolean): Completion[] {
  const out: Completion[] = [];
  const snippet = (template: string, label: string, displayLabel: string, detail: string, boost = -1) =>
    out.push(snippetCompletion(template, { label, displayLabel, detail, type: "text", boost, info: () => info({ code: template.replace(/\$\{(\w*)\}/g, "$1").replace(/\t/g, "    ") }) }));
  if (empty) snippet(MULTI_STAGE, "FROM", "FROM … AS build", t("dockerfileCompletion.snippet.multiStage", "A multi-stage build"), 99);
  const stage = stageAt(model, line);
  if (stage >= 0) {
    const manager = packageManager(model, line);
    if (manager) {
      const run = CACHE_RUN[manager];
      snippet(run.template(model.escape), "RUN", "RUN --mount=type=cache", t("dockerfileCompletion.snippet.cacheRun", "Keeps {{tool}}'s downloads between builds", { tool: run.tool }));
    }
    const user = nonRootUser(baseImageOf(model, stage));
    const shown = user.split("\n").at(-1)!.replace(/\$\{(\w*)\}/g, "$1");
    snippet(user, "USER", shown, t("dockerfileCompletion.snippet.user", "Runs as a user that isn't root"));
    snippet(
      `HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 ${model.escape}\n\tCMD \${curl -fsS http://localhost:8080/ || exit 1}`,
      "HEALTHCHECK",
      "HEALTHCHECK … CMD",
      t("dockerfileCompletion.snippet.healthcheck", "Checks that the app answers"),
    );
    snippet('CMD ["${executable}", "${argument}"]', "CMD", 'CMD ["…"]', t("dockerfileCompletion.snippet.exec", "Exec form: no shell, and signals reach the app"));
    snippet('ENTRYPOINT ["${executable}"]', "ENTRYPOINT", 'ENTRYPOINT ["…"]', t("dockerfileCompletion.snippet.exec", "Exec form: no shell, and signals reach the app"));
  }
  return out;
}

// ───────────── Sources ─────────────

function keywords(spot: Extract<Spot, { kind: "keyword" }>, model: DocModel, line: number): CompletionResult {
  const list = spot.onbuild ? KEYWORDS.filter((k) => k !== "ONBUILD" && k !== "FROM") : KEYWORDS;
  const options: Completion[] = list.map((k) => {
    const option: Completion = { label: k, type: "keyword", apply: `${k} `, info: INSTRUCTIONS[k] ? () => info({ text: INSTRUCTIONS[k].summary, code: INSTRUCTIONS[k].forms[0] }) : undefined };
    if (OPENS_AGAIN.has(k)) reopen.add(option);
    return option;
  });
  return { from: spot.from, options: spot.onbuild ? options : [...options, ...snippets(model, line, spot.empty)], validFor: /^[A-Za-z]*$/ };
}

/** Stage names a line can name: those defined above it. */
function stagesAbove(model: DocModel, line: number): ImageSuggestion[] {
  return model.stages.filter((s) => s.name && s.line < line).map((s) => ({ name: s.name!, source: "stage" as const, about: "", official: false, pulls: null }));
}

/** The names the local source offers for an image: stages, the engine's images and the built-in list, best first. */
export function localImageCandidates(model: DocModel, line: number, images: Image[], typed: string): ImageSuggestion[] {
  return rankImages([...stagesAbove(model, line), ...localImages(images), ...builtInImages()], typed);
}

function images(spot: Extract<Spot, { kind: "image" }>, model: DocModel, imageList: Image[]): CompletionResult {
  const lines = new Map(model.stages.map((s) => [s.name, s.line]));
  const options = localImageCandidates(model, spot.line, imageList, spot.typed).map((s, i) =>
    imageOption(s, i, s.source === "stage" ? t("dockerfileCompletion.detail.stage", "Stage, line {{line}}", { line: lines.get(s.name) ?? 0 }) : undefined),
  );
  // No validFor: the list holds the best 50 for what's typed, so each keystroke asks again (it's cheap).
  return { from: spot.from, options };
}

function variables(spot: Extract<Spot, { kind: "variable" }>, context: CompletionContext, model: DocModel): CompletionResult {
  const declared = declsInScope(model, spot.line);
  const owner = model.owner[spot.line - 1];
  const onFrom = owner >= 0 && model.instructions[owner].keyword === "FROM";
  const after = context.state.sliceDoc(context.pos, context.pos + 1);
  const close = spot.braced && after !== "}" ? "}" : "";
  const options: Completion[] = declared.map((d, i) => ({
    label: d.name,
    type: "variable",
    apply: d.name + close,
    detail: d.kind === "ARG" ? t("dockerfileCompletion.detail.arg", "ARG, line {{line}}", { line: d.line }) : t("dockerfileCompletion.detail.env", "ENV, line {{line}}", { line: d.line }),
    info: d.value ? () => info({ text: t("dockerfileCompletion.info.value", "Set to:"), code: d.value! }) : undefined,
    boost: 50 - Math.min(i, 49),
  }));
  const names = new Set(declared.map((d) => d.name));
  for (const a of PREDEFINED_ARGS) {
    if (names.has(a.name)) continue;
    const declareFirst = !onFrom && DECLARE_FIRST.has(a.name);
    options.push({
      label: a.name,
      type: "variable",
      apply: a.name + close,
      detail: declareFirst ? t("dockerfileCompletion.detail.declareFirst", "BuildKit, after ARG {{name}}", { name: a.name }) : t("dockerfileCompletion.detail.buildkit", "BuildKit"),
      info: a.about(),
      boost: declareFirst ? -20 : -10,
    });
  }
  return { from: spot.from, options, validFor: /^\w*$/ };
}

function argNames(spot: Extract<Spot, { kind: "argName" }>, model: DocModel): CompletionResult {
  const stage = stageAt(model, spot.line);
  const here = new Set(model.decls.filter((d) => d.kind === "ARG" && d.stage === stage).map((d) => d.name));
  const options: Completion[] = [];
  if (stage >= 0) {
    for (const d of model.decls.filter((d) => d.kind === "ARG" && d.stage === -1 && !here.has(d.name))) {
      options.push({
        label: d.name,
        type: "variable",
        detail: t("dockerfileCompletion.detail.globalArg", "ARG before FROM, line {{line}}", { line: d.line }),
        info: t("dockerfileCompletion.info.redeclare", "An ARG declared before the first FROM only reaches FROM lines. Declaring it again here lets this stage use it."),
        boost: 20,
      });
    }
  }
  for (const a of PREDEFINED_ARGS.filter((a) => DECLARE_FIRST.has(a.name) && !here.has(a.name))) {
    options.push({ label: a.name, type: "variable", detail: t("dockerfileCompletion.detail.buildkit", "BuildKit"), info: a.about() });
  }
  return { from: spot.from, options, validFor: /^\w*$/ };
}

function flags(spot: Extract<Spot, { kind: "flag" }>): CompletionResult | null {
  const list = (FLAGS[spot.keyword] ?? []).filter((f) => f.repeats || !spot.used.includes(f.name));
  if (!list.length) return null;
  return {
    from: spot.from,
    validFor: /^-{0,2}[\w-]*$/,
    options: list.map((f) => {
      const option: Completion = { label: `--${f.name}${f.value ? "=" : ""}`, type: "property", info: f.about() };
      if (f.value) reopen.add(option);
      return option;
    }),
  };
}

function mountKeys(spot: Extract<Spot, { kind: "mountKey" }>): CompletionResult {
  const keys = MOUNT_KEYS.filter((k) => !spot.used.includes(k.name) && (!spot.type || !k.types || k.types.includes(spot.type)));
  return {
    from: spot.from,
    validFor: IDENT,
    options: keys.map((k) => {
      const option: Completion = { label: `${k.name}=`, type: "property", info: k.about() };
      reopen.add(option);
      return option;
    }),
  };
}

function mountValueList(spot: Extract<Spot, { kind: "mountValue" }>, model: DocModel, line: number): Word[] {
  if (spot.key === "target" || spot.key === "dst" || spot.key === "destination") {
    if (spot.type !== "cache") return [];
    const manager = packageManager(model, line);
    const tool = manager ? CACHE_RUN[manager].tool : null;
    const list = mountValues("target");
    return tool ? [...list.filter((w) => CACHE_TARGETS.find((c) => c.path === w.name)?.tool === tool), ...list.filter((w) => CACHE_TARGETS.find((c) => c.path === w.name)?.tool !== tool)] : list;
  }
  return mountValues(spot.key);
}

/** What the local source answers at a spot, or null when another source answers it (or none does). */
export function localResult(spot: Spot, context: CompletionContext, imageList: Image[], engine: EngineKind | null): CompletionResult | null {
  const model = modelOf(context.state.doc);
  const line = context.state.doc.lineAt(context.pos).number;
  switch (spot.kind) {
    case "keyword":
      return keywords(spot, model, line);
    case "directive":
      return words(DIRECTIVES, spot.from, { validFor: /^[A-Za-z]*$/, reopen: true });
    case "syntax":
      return words(SYNTAXES, spot.from);
    case "escape":
      return { from: spot.from, options: [{ label: "`", info: t("dockerfileCompletion.escape.backtick", "Lets Windows paths keep their backslashes") }, { label: "\\", info: t("dockerfileCompletion.escape.backslash", "The usual escape character") }] };
    case "checkOption":
      return words(CHECK_OPTIONS, spot.from, { validFor: /^[A-Za-z]*$/, reopen: true });
    case "checkError":
      return words([{ name: "true", about: () => "" }, { name: "false", about: () => "" }], spot.from);
    case "checkName": {
      const all: Word[] = [{ name: "all", about: () => t("dockerfileCompletion.check.all", "Every check") }, ...CHECKS];
      return words(
        all.filter((c) => !spot.used.includes(c.name)),
        spot.from,
        { validFor: /^\w*$/ },
      );
    }
    case "flag":
      return flags(spot);
    case "flagValue":
      return words(flagValues(spot.flag), spot.from, { validFor: /^[\w$/.:-]*$/ });
    case "mountKey":
      return mountKeys(spot);
    case "mountValue": {
      const list = mountValueList(spot, model, line);
      return list.length ? words(list, spot.from, { validFor: /^[\w/.-]*$/, inline: spot.key === "target" || spot.key === "dst" || spot.key === "destination" }) : null;
    }
    case "variable":
      return variables(spot, context, model);
    case "image":
      return images(spot, model, imageList);
    case "tag": {
      if (spot.repository.includes("$") || model.stages.some((s) => s.name === spot.repository)) return null;
      const tags = matchTags(localTags(imageList, spot.repository, engine), spot.typed);
      return tags.length ? { from: spot.from, options: tags.map((tag, i) => tagOption(tag, i, 10)) } : null;
    }
    case "as": {
      const option: Completion = { label: "AS", type: "keyword", apply: "AS ", info: t("dockerfileCompletion.info.as", "Names the stage, so later stages can start FROM it or COPY --from it") };
      return { from: spot.from, options: [option], validFor: /^[A-Za-z]*$/ };
    }
    case "protocol":
      return words(
        [
          { name: "tcp", about: () => t("dockerfileCompletion.protocol.tcp", "TCP, what EXPOSE means without a protocol") },
          { name: "udp", about: () => t("dockerfileCompletion.protocol.udp", "UDP") },
        ],
        spot.from,
        { validFor: /^[a-z]*$/ },
      );
    case "user":
      return words(usersFor(baseImageOf(model, stageAt(model, spot.line))), spot.from, { validFor: /^[\w$-]*$/ });
    case "signal":
      return words(SIGNALS, spot.from, { validFor: /^\w*$/ });
    case "healthcheck":
      return words(
        [
          { name: "CMD", about: () => t("dockerfileCompletion.healthcheck.cmd", "Runs a command to check the container: exit 0 means healthy") },
          { name: "NONE", about: () => t("dockerfileCompletion.healthcheck.none", "Turns off the health check the base image has") },
        ],
        spot.from,
        { validFor: /^[A-Za-z]*$/, apply: (w) => `${w.name} ` },
      );
    case "shell":
      return words(shells(baseImageOf(model, stageAt(model, spot.line))), spot.from);
    case "argName":
      return argNames(spot, model);
    default:
      return null;
  }
}

/**
 * The synchronous source. The first image or tag completion on an engine whose images the app
 * hasn't read waits for that one read; every other answer is immediate, and typing re-answers
 * through `live` without asking again.
 */
export function localSource(deps: LocalDeps) {
  const sync: Sync = (context) => {
    const spot = spotAt(context.state, context.pos);
    if (!spot || (!context.explicit && NEEDS_TEXT.has(spot.kind) && !spot.typed && !(spot.kind === "keyword" && spot.onbuild))) return null;
    const engine = deps.engine();
    if ((spot.kind === "image" || spot.kind === "tag") && engine) {
      const held = engineImagesNow(engine);
      return held ? localResult(spot, context, held, engine) : undefined;
    }
    return localResult(spot, context, [], engine);
  };
  return (context: CompletionContext): CompletionResult | Promise<CompletionResult | null> => {
    const now = sync(context);
    if (now !== undefined) return live(now, context.pos, sync);
    return engineImages(deps.engine()!).then(() => (context.aborted ? null : live(sync(context) ?? null, context.pos, sync)));
  };
}

/** Image names the local source can show here, lower-cased, so registries' answers leave them out. */
export function localNames(model: DocModel, line: number, engine: EngineKind | null): Set<string> {
  const held = (engine && engineImagesNow(engine)) || [];
  return new Set([...stagesAbove(model, line), ...localImages(held), ...builtInImages()].map((s) => s.name.toLowerCase()));
}
