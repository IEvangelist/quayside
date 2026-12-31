/**
 * Completion from registries: image names from Docker Hub, Quay and Microsoft Artifact Registry
 * search, GitHub packages and signed-in registries' repositories; tags; and the digest after `@`.
 * Answers already in the cache come back at once. Otherwise the source waits 150 ms after the last
 * keystroke, and the next keystroke cancels it (`imageSuggest.ts` keeps one request at a time per
 * registry and drops what's still waiting). It names what's left out by the local source, so an
 * image shows once. Off when the registry suggestions setting is.
 */
import type { Completion, CompletionContext, CompletionResult } from "@codemirror/autocomplete";
import type { EditorView } from "@codemirror/view";
import type { EngineKind, Registry, TagDetails } from "../api";
import { formatBytes } from "../format";
import { t } from "../i18n";
import {
  cachedDetails,
  cachedImages,
  cachedTags,
  engineImagesNow,
  hostLabel,
  hostOf,
  localTags,
  matchTags,
  parseReference,
  quiet,
  rankImages,
  registryHosts,
  registryPlan,
  remoteImages,
  remoteTags,
  signedIn,
  signedInNow,
  tagDetails,
  type Fetched,
  type RemoteImages,
  type TagSuggestion,
} from "../imageSuggest";
import { formatList } from "../lists";
import { localNames } from "./local";
import { modelOf } from "./model";
import { spotAt, type Spot } from "./spot";
import { imageOption, info, noticeField, notify, tagOption, type Notice } from "./ui";

export interface RegistryDeps {
  engine: () => EngineKind | null;
  /** Whether registries may be asked: the registry suggestions setting. */
  enabled: () => boolean;
  /** When the document last changed in `view`, to wait 150 ms after the last keystroke. */
  lastEdit: (view: EditorView | undefined) => number;
}

/** Says in the footer what's being asked or what didn't answer, only when that changes. */
function tell(view: EditorView | undefined, notice: Notice | null) {
  const now = view?.state.field(noticeField, false);
  if (JSON.stringify(now ?? null) !== JSON.stringify(notice)) notify(view, notice);
}

function cancellable(context: CompletionContext): AbortSignal {
  const controller = new AbortController();
  context.addEventListener("abort", () => controller.abort(), { onDocChange: true });
  return controller.signal;
}

// ───────────── Images ─────────────

function imageResult(spot: Extract<Spot, { kind: "image" }>, context: CompletionContext, engine: EngineKind | null, registries: Registry[], remote: RemoteImages | null): CompletionResult | null {
  const model = modelOf(context.state.doc);
  const shown = localNames(model, spot.line, engine);
  const candidates = [...registryHosts(spot.typed, registries), ...(remote?.items ?? [])].filter((s) => !shown.has(s.name.toLowerCase()));
  const options = rankImages(candidates, spot.typed).map((s, i) => imageOption(s, i));
  return options.length ? { from: spot.from, options } : null;
}

function images(spot: Extract<Spot, { kind: "image" }>, context: CompletionContext, deps: RegistryDeps): CompletionResult | null | Promise<CompletionResult | null> {
  const engine = deps.engine();
  const held = engine ? signedInNow(engine) : [];
  if (!held) return signedIn(engine!).then((registries) => (context.aborted ? null : imagesWith(spot, context, deps, engine, registries)));
  return imagesWith(spot, context, deps, engine, held);
}

function imagesWith(spot: Extract<Spot, { kind: "image" }>, context: CompletionContext, deps: RegistryDeps, engine: EngineKind | null, registries: Registry[]) {
  const plan = registryPlan(spot.typed, registries);
  const cached = cachedImages(plan);
  if (!plan.length || cached) {
    tell(context.view, cached?.failed.length ? { pending: [], failed: cached.failed } : null);
    return imageResult(spot, context, engine, registries, cached ?? null);
  }
  const signal = cancellable(context);
  return (async () => {
    if (!(await quiet(deps.lastEdit(context.view), signal))) return null;
    tell(context.view, { pending: [...new Set(plan.map((s) => hostLabel(s.host === "github" ? "ghcr.io" : s.host)))], failed: [] });
    const remote = await remoteImages(plan, signal);
    if (!remote || signal.aborted) return null;
    tell(context.view, remote.failed.length ? { pending: [], failed: remote.failed } : null);
    return imageResult(spot, context, engine, registries, remote);
  })();
}

// ───────────── Tags ─────────────

function tagResult(spot: Extract<Spot, { kind: "tag" }>, engine: EngineKind | null, answer: Fetched<TagSuggestion[]>): CompletionResult | null {
  if (!answer?.ok) return null;
  const local = new Set(localTags((engine && engineImagesNow(engine)) || [], spot.repository, engine).map((tag) => tag.name));
  const tags = matchTags(
    answer.value.filter((tag) => !local.has(tag.name)),
    spot.typed,
  );
  return tags.length ? { from: spot.from, options: tags.map((tag, i) => tagOption(tag, i)) } : null;
}

function tags(spot: Extract<Spot, { kind: "tag" }>, context: CompletionContext, deps: RegistryDeps): CompletionResult | null | Promise<CompletionResult | null> {
  const repository = spot.repository;
  const model = modelOf(context.state.doc);
  if (!repository || repository.includes("$") || model.stages.some((s) => s.name === repository)) return null;
  const engine = deps.engine();
  const label = hostLabel(hostOf(repository));
  const cached = cachedTags(repository, engine);
  if (cached) {
    tell(context.view, cached.ok ? null : { pending: [], failed: [label] });
    return tagResult(spot, engine, cached);
  }
  const signal = cancellable(context);
  return (async () => {
    if (!(await quiet(deps.lastEdit(context.view), signal))) return null;
    tell(context.view, { pending: [label], failed: [] });
    const answer = await remoteTags(repository, engine, signal);
    if (!answer || signal.aborted) return null;
    tell(context.view, answer.ok ? null : { pending: [], failed: [label] });
    return tagResult(spot, engine, answer);
  })();
}

// ───────────── Digests ─────────────

function digestResult(spot: Extract<Spot, { kind: "digest" }>, tag: string, answer: Fetched<TagDetails>): CompletionResult | null {
  if (!answer?.ok) return null;
  const d = answer.value;
  const rows: [string, string][] = [];
  if (d.platforms.length) rows.push([t("dockerfileCompletion.info.platforms", "Platforms"), formatList(d.platforms)]);
  if (d.size) rows.push([t("dockerfileCompletion.info.size", "Size"), formatBytes(d.size)]);
  const options: Completion[] = [
    {
      label: d.digest,
      type: "constant",
      detail: t("dockerfileCompletion.detail.digest", "{{tag}}, every platform", { tag }),
      info: () => info({ text: t("dockerfileCompletion.info.digest", "Pins {{tag}} as it is now: a later push to the tag won't change what this builds from.", { tag }), rows }),
      boost: 10,
    },
  ];
  if (d.platformDigest && d.platformDigest !== d.digest && d.platform) {
    options.push({
      label: d.platformDigest,
      type: "constant",
      detail: t("dockerfileCompletion.detail.platformDigest", "{{tag}}, {{platform}} only", { tag, platform: d.platform }),
      info: () => info({ text: t("dockerfileCompletion.info.platformDigest", "Pins one platform's image, so the build can't run on another.") }),
    });
  }
  return { from: spot.from, options };
}

function digests(spot: Extract<Spot, { kind: "digest" }>, context: CompletionContext, deps: RegistryDeps): CompletionResult | null | Promise<CompletionResult | null> {
  if (!spot.reference || spot.reference.includes("$")) return null;
  const ref = parseReference(spot.reference);
  const tag = ref.tag || "latest";
  const reference = ref.tag ? spot.reference : `${spot.reference}:latest`;
  const label = hostLabel(hostOf(reference));
  const cached = cachedDetails(reference);
  if (cached) {
    tell(context.view, cached.ok ? null : { pending: [], failed: [label] });
    return digestResult(spot, tag, cached);
  }
  const signal = cancellable(context);
  return (async () => {
    if (!(await quiet(deps.lastEdit(context.view), signal))) return null;
    tell(context.view, { pending: [label], failed: [] });
    const answer = await tagDetails(reference, signal);
    if (!answer || signal.aborted) return null;
    tell(context.view, answer.ok ? null : { pending: [], failed: [label] });
    return digestResult(spot, tag, answer);
  })();
}

export function registrySource(deps: RegistryDeps) {
  return (context: CompletionContext): CompletionResult | null | Promise<CompletionResult | null> => {
    if (!deps.enabled()) return null;
    const spot = spotAt(context.state, context.pos);
    switch (spot?.kind) {
      case "image":
        return images(spot, context, deps);
      case "tag":
        return tags(spot, context, deps);
      case "digest":
        return digests(spot, context, deps);
      default:
        return null;
    }
  };
}
