/**
 * Completion from registries: image names from Docker Hub, Quay and Microsoft Artifact Registry
 * search, GitHub packages and signed-in registries' repositories; tags; and the digest after `@`.
 * What the cache holds answers at once, keystroke by keystroke (`live`). Otherwise the source waits
 * 150 ms after the last keystroke, and the next keystroke cancels it (`imageSuggest.ts` keeps one
 * request at a time per registry and drops what's still waiting). It leaves out every name the
 * local source can show, so an image is listed once. Off when the registry suggestions setting is.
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
  type PlanStep,
  type RemoteImages,
  type TagSuggestion,
} from "../imageSuggest";
import { formatList } from "../lists";
import { live, type Sync } from "./live";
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

const failed = (names: string[]): Notice | null => (names.length ? { pending: [], failed: names } : null);

function cancellable(context: CompletionContext): AbortSignal {
  const controller = new AbortController();
  context.addEventListener("abort", () => controller.abort(), { onDocChange: true });
  return controller.signal;
}

type ImageSpot = Extract<Spot, { kind: "image" }>;
type TagSpot = Extract<Spot, { kind: "tag" }>;
type DigestSpot = Extract<Spot, { kind: "digest" }>;

// ───────────── Images ─────────────

function imageResult(spot: ImageSpot, context: CompletionContext, engine: EngineKind | null, registries: Registry[], remote: RemoteImages | null): CompletionResult | null {
  const shown = localNames(modelOf(context.state.doc), spot.line, engine);
  const candidates = [...registryHosts(spot.typed, registries), ...(remote?.items ?? [])].filter((s) => !shown.has(s.name.toLowerCase()));
  const options = rankImages(candidates, spot.typed).map((s, i) => imageOption(s, i));
  return options.length ? { from: spot.from, options } : null;
}

const pendingLabels = (plan: PlanStep[]) => [...new Set(plan.map((s) => hostLabel(s.host === "github" ? "ghcr.io" : s.host)))];

// ───────────── Tags and digests ─────────────

function tagResult(spot: TagSpot, engine: EngineKind | null, answer: Fetched<TagSuggestion[]>): CompletionResult | null {
  if (!answer?.ok) return null;
  const local = new Set(localTags((engine && engineImagesNow(engine)) || [], spot.repository, engine).map((tag) => tag.name));
  const tags = matchTags(
    answer.value.filter((tag) => !local.has(tag.name)),
    spot.typed,
  );
  return tags.length ? { from: spot.from, options: tags.map((tag, i) => tagOption(tag, i)) } : null;
}

function digestTarget(spot: DigestSpot): { reference: string; tag: string } {
  const ref = parseReference(spot.reference);
  return { reference: ref.tag ? spot.reference : `${spot.reference}:latest`, tag: ref.tag || "latest" };
}

function digestResult(spot: DigestSpot, tag: string, answer: Fetched<TagDetails>): CompletionResult | null {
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

const usable = (repository: string, context: CompletionContext) => !!repository && !repository.includes("$") && !modelOf(context.state.doc).stages.some((s) => s.name === repository);

// ───────────── The source ─────────────

export function registrySource(deps: RegistryDeps) {
  /** What the cache answers now, with the footer's notice; undefined when a registry has to be asked. */
  const fromCache = (context: CompletionContext): { result: CompletionResult | null; notice: Notice | null } | undefined => {
    if (!deps.enabled()) return { result: null, notice: null };
    const spot = spotAt(context.state, context.pos);
    const engine = deps.engine();
    switch (spot?.kind) {
      case "image": {
        const registries = engine ? signedInNow(engine) : [];
        if (!registries) return undefined;
        const plan = registryPlan(spot.typed, registries);
        const cached = cachedImages(plan);
        if (plan.length && !cached) return undefined;
        return { result: imageResult(spot, context, engine, registries, cached ?? null), notice: failed(cached?.failed ?? []) };
      }
      case "tag": {
        if (!usable(spot.repository, context)) return { result: null, notice: null };
        const cached = cachedTags(spot.repository, engine);
        if (!cached) return undefined;
        return { result: tagResult(spot, engine, cached), notice: failed(cached.ok ? [] : [hostLabel(hostOf(spot.repository))]) };
      }
      case "digest": {
        if (!usable(spot.reference, context)) return { result: null, notice: null };
        const { reference, tag } = digestTarget(spot);
        const cached = cachedDetails(reference);
        if (!cached) return undefined;
        return { result: digestResult(spot, tag, cached), notice: failed(cached.ok ? [] : [hostLabel(hostOf(reference))]) };
      }
      default:
        return { result: null, notice: null };
    }
  };

  const sync: Sync = (context) => fromCache(context)?.result;

  /** Asks the registry for the spot at `context`, once the typing has paused. */
  const ask = async (context: CompletionContext): Promise<CompletionResult | null> => {
    const spot = spotAt(context.state, context.pos);
    const engine = deps.engine();
    const signal = cancellable(context);
    if (!(await quiet(deps.lastEdit(context.view), signal))) return null;
    switch (spot?.kind) {
      case "image": {
        const registries = engine ? await signedIn(engine) : [];
        const plan = registryPlan(spot.typed, registries);
        tell(context.view, { pending: pendingLabels(plan), failed: [] });
        const remote = await remoteImages(plan, signal);
        if (!remote || signal.aborted) return null;
        tell(context.view, failed(remote.failed));
        return imageResult(spot, context, engine, registries, remote);
      }
      case "tag": {
        const label = hostLabel(hostOf(spot.repository));
        tell(context.view, { pending: [label], failed: [] });
        const answer = await remoteTags(spot.repository, engine, signal);
        if (!answer || signal.aborted) return null;
        tell(context.view, failed(answer.ok ? [] : [label]));
        return tagResult(spot, engine, answer);
      }
      case "digest": {
        const { reference, tag } = digestTarget(spot);
        const label = hostLabel(hostOf(reference));
        tell(context.view, { pending: [label], failed: [] });
        const answer = await tagDetails(reference, signal);
        if (!answer || signal.aborted) return null;
        tell(context.view, failed(answer.ok ? [] : [label]));
        return digestResult(spot, tag, answer);
      }
      default:
        return null;
    }
  };

  return (context: CompletionContext): CompletionResult | Promise<CompletionResult | null> => {
    const now = fromCache(context);
    if (now) {
      tell(context.view, now.notice);
      return live(now.result, context.pos, sync);
    }
    return ask(context).then((result) => (context.aborted ? null : live(result, context.pos, sync)));
  };
}
