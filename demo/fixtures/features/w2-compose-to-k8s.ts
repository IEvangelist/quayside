/**
 * Compose to Kubernetes (docs/specs/w2-compose-to-k8s.md): Preview for Kubernetes on the shop and
 * blog apps, as the converter makes them. `w2-compose-to-k8s.json` is written by the Rust test
 * `kube::convert::tests::the_demo_shows_what_the_converter_makes` from the same samples, so the
 * demo shows the converter's real report, objects and diffs. Choices the data has no variant for
 * change the report's picks in place. Plans and deploys answer from memory: Quayside's cluster
 * and prod-admin don't have the app yet, and kind-quayside has an older shop, so deploying there
 * changes api and deletes a Service the app no longer has.
 */
import type { EngineErrorPayload } from "../../../src/lib/api";
import type { Conversion, ConvertChoices, DeployPlan, Deployed, ImageNeed, ImageStep, SavedFolder } from "../../../src/lib/convert";
import type { ObjectDiff } from "../../../src/lib/helm";
import { job, sender, type Args, type Handler } from "../plumbing";
import { scenario } from "../world";
import raw from "./w2-compose-to-k8s.json";

const id = "w2-compose-to-k8s";

export const scenarios: Record<string, string> = {
  [`${id}-cant-read`]: "The shop app's compose file can't be read, so Preview for Kubernetes says why.",
  [`${id}-plan-fails`]: "The cluster refuses the dry run Deploy asks for.",
  [`${id}-not-ready`]: "Deploying works, but the db StatefulSet isn't ready within 3 minutes.",
  [`${id}-deploy-fails`]: "The API server rejects the apply partway through deploying.",
  [`${id}-held`]: "The folder picked for Save as Kustomize Folder has an edited web.yaml and README.md, so Save asks before replacing them.",
};

const is = (name: string) => scenario === `${id}-${name}`;
const OWN = "quayside";

interface Variant {
  context: string | null;
  picks: Record<string, string>;
  conversion: Conversion;
}

interface AppData {
  variants: Variant[];
  added: ObjectDiff[];
  redeploy?: ObjectDiff[];
  images: (ImageNeed & { buildFirst: boolean })[];
}

const data = raw as unknown as { apps: Record<string, AppData> };

const fail = (message: string, code: EngineErrorPayload["code"] = "command", detail: string | null = null) => Promise.reject({ code, message, detail } satisfies EngineErrorPayload);

function appFor(file: unknown): [string, AppData] | undefined {
  return Object.entries(data.apps).find(([, a]) => a.variants[0].conversion.file === file);
}

const listOf = (items: string[]) => (items.length <= 1 ? items.join("") : `${items.slice(0, -1).join(", ")} and ${items[items.length - 1]}`);

/** The variant made for this kind of cluster with the most of these picks, then the rest of the picks set on it. */
function convert(app: AppData, choices: ConvertChoices, context: string | null): Conversion {
  const own = context === OWN;
  const picks = choices.picks ?? {};
  const fits = app.variants.filter((v) => (v.context === OWN) === own && Object.entries(v.picks).every(([k, p]) => picks[k] === p));
  const variant = fits.sort((a, b) => Object.keys(b.picks).length - Object.keys(a.picks).length)[0] ?? app.variants[0];
  const c: Conversion = structuredClone(variant.conversion);
  c.context = context;
  for (const item of c.report) {
    const pick = picks[item.id];
    if (pick && item.options.some((o) => o.id === pick && !o.unavailable)) item.chosen = pick;
  }
  builds(c, choices.registry?.trim() || null);
  const ns = choices.namespace?.trim();
  if (ns && ns !== c.namespace) {
    const was = c.namespace;
    c.namespace = ns;
    for (const o of c.objects.filter((o) => o.kind === "Namespace")) {
      o.name = ns;
      o.yaml = o.yaml.replace(`name: ${was}`, `name: ${ns}`);
    }
    for (const f of c.files) f.objects = f.objects.map((o) => (o.kind === "Namespace" ? { ...o, name: ns } : o));
  }
  c.summary = { ...c.summary, check: count(c, "check"), changed: count(c, "changed"), leftOut: count(c, "leftOut"), kept: count(c, "kept") };
  return c;
}

const count = (c: Conversion, verdict: string) => c.report.filter((i) => i.verdict === verdict).length;

/** The builds item, its images and the objects that name them, as the picked way of getting images to the cluster says. */
function builds(c: Conversion, registry: string | null) {
  const item = c.report.find((i) => i.id === "builds");
  if (!item) return;
  const how = item.chosen === "import" ? "import" : item.chosen === "push" ? "push" : "asIs";
  const base = item.detail.slice(0, item.detail.indexOf("reach it. ") + "reach it. ".length);
  const first = c.images[0]?.local ?? "";
  if (how === "import") {
    item.verdict = "changed";
    item.detail = `${base}Deploying copies them from the engine into Quayside's cluster, with no registry, and the pods use them with imagePullPolicy: IfNotPresent.`;
  } else if (how === "push" && registry) {
    item.verdict = "changed";
    item.detail = `${base}Deploying tags them for ${registry}, as ${registry}/${first}, and pushes them there; pods pull them each time they start.`;
  } else if (how === "push") {
    item.verdict = "check";
    item.detail = `${base}Enter the registry to push them to, like ghcr.io/you.`;
  } else {
    item.verdict = "check";
    item.detail = `${base}The manifests name them as they are, so the cluster has to find them in a registry it already reaches.`;
  }
  for (const image of c.images) {
    image.how = how;
    image.image = how === "push" && registry ? `${registry}/${image.local}` : image.local;
    if (image.image !== image.local) for (const o of c.objects) o.yaml = o.yaml.replaceAll(`image: ${image.local}`, `image: ${image.image}`);
  }
  // Items sort by verdict, as the converter sorts them.
  const order = ["check", "changed", "leftOut", "kept"];
  c.report.sort((a, b) => order.indexOf(a.verdict) - order.indexOf(b.verdict));
}

// ───────────── Plans ─────────────

const plans = new Map<string, { plan: DeployPlan; app: string }>();
let planCount = 0;

function inNamespace(objects: ObjectDiff[], from: string, to: string): ObjectDiff[] {
  if (from === to) return objects;
  const swap = (text: string, key: string) => (text.trim() === `${key}: ${from}` ? text.replace(`${key}: ${from}`, `${key}: ${to}`) : text);
  return objects.map((o) => ({
    ...o,
    name: o.kind === "Namespace" ? to : o.name,
    namespace: o.namespace === from ? to : o.namespace,
    lines: o.lines.map((l) => ({ ...l, text: o.kind === "Namespace" ? swap(l.text, "name") : swap(l.text, "namespace") })),
  }));
}

/** What a plan does, in a sentence, as the backend says it. */
function summarize(objects: ObjectDiff[]): string {
  const named = (change: ObjectDiff["change"]) => objects.filter((o) => o.change === change).map((o) => `${o.kind} ${o.name}`);
  const parts = (
    [
      ["added", "creates"],
      ["changed", "changes"],
      ["removed", "deletes"],
    ] as const
  ).flatMap(([change, verb]) => (named(change).length ? [`${verb} ${listOf(named(change))}`] : []));
  if (!parts.length) return "changes nothing in the cluster";
  const same = objects.filter((o) => o.change === "unchanged").length;
  return parts.join("; ") + (same === 1 ? "; 1 other object stays as it is" : same ? `; ${same} other objects stay as they are` : "");
}

function plan(a: Args): Promise<DeployPlan> {
  const found = appFor(a.file);
  if (!found) return fail("The demo converts the shop and blog apps.", "invalidInput");
  const [name, app] = found;
  const context = String(a.context);
  const c = convert(app, a.choices as ConvertChoices, context);
  const there = context === "kind-quayside" && !!app.redeploy && c.namespace === "shop";
  const shown = app.variants[0].conversion.namespace;
  const objects = there ? app.redeploy! : inNamespace(app.added, shown, c.namespace);
  const moved = c.images.filter((i) => i.how !== "asIs");
  const images: ImageStep[] = c.images.map((i) => ({ ...i, buildFirst: i.how !== "asIs" && !!app.images.find((x) => x.service === i.service)?.buildFirst }));
  const restarts = there
    ? c.objects
        .filter((o) => (o.kind === "Deployment" || o.kind === "StatefulSet") && o.services.some((s) => moved.some((m) => m.service === s)))
        .filter((o) => objects.some((d) => d.kind === o.kind && d.name === o.name && d.change === "unchanged"))
        .map((o) => `${o.kind.toLowerCase()}/${o.name}`)
    : [];
  const result: DeployPlan = {
    id: `plan-demo-${++planCount}`,
    app: name,
    context,
    namespace: c.namespace,
    objects,
    checked: there ? "server" : "local",
    images,
    replaces: [],
    restarts,
    summary: summarize(objects),
  };
  plans.set(result.id, { plan: result, app: name });
  return job<DeployPlan>(a.jobId, (resolve, reject) => {
    const t = window.setTimeout(
      () =>
        is("plan-fails")
          ? reject({ code: "command", message: "error: You must be logged in to the server (the server has asked for the client to provide credentials)", detail: null })
          : resolve(result),
      600,
    );
    return () => window.clearTimeout(t);
  });
}

// ───────────── Deploying ─────────────

const RESOURCE: Record<string, string> = {
  Namespace: "namespace",
  NetworkPolicy: "networkpolicy.networking.k8s.io",
  ConfigMap: "configmap",
  Secret: "secret",
  Service: "service",
  PersistentVolumeClaim: "persistentvolumeclaim",
  StatefulSet: "statefulset.apps",
  Deployment: "deployment.apps",
  Job: "job.batch",
};

function deploy(a: Args): Promise<Deployed> {
  const stored = plans.get(String(a.planId));
  if (!stored) return fail("That preview isn't here any more. Check with the cluster again, then deploy.", "invalidInput");
  const { plan: p } = stored;
  const send = sender<string[]>(a.onOutput);
  const own = p.context === OWN;
  const lines: string[] = [];
  for (const i of p.images.filter((i) => i.buildFirst)) {
    lines.push(`${i.service} | building ${i.local}`, `${i.service} | #1 [internal] load build definition from Dockerfile`, `${i.service} | #5 [1/1] FROM docker.io/library/busybox:1.37.0`, `${i.service} | #6 exporting to image`, `${i.service} | #6 naming to ${i.local} done`);
  }
  for (const i of p.images.filter((i) => i.how === "import")) {
    const name = i.local.includes("/") ? i.local : `docker.io/library/${i.local}`;
    lines.push(`Copying ${name} from WSL Containers into the cluster…`, `${name} is in the cluster`);
  }
  for (const i of p.images.filter((i) => i.how === "push")) lines.push(`Pushing ${i.image}…`, `${i.service} | latest: digest: sha256:4f2a8c1e9b7d3f60a5e2c8b1d9f7a3e6c2b8d4f1a7e9c3b5d2f8a6e4c1b9d7f3 size: 527`);
  const applied = p.objects.filter((o) => o.change !== "removed");
  lines.push(`Applying ${applied.length === 1 ? "1 object" : `${applied.length} objects`} to ${p.context} in ${p.namespace}…`);
  for (const o of applied) lines.push(`${RESOURCE[o.kind] ?? o.kind.toLowerCase()}/${o.name} serverside-applied`);
  if (is("deploy-fails")) {
    const stop = lines.findIndex((l) => l.startsWith("Applying")) + 4;
    return job<Deployed>(a.jobId, (_resolve, reject) => {
      let i = 0;
      const timer = window.setInterval(() => {
        if (i < Math.min(lines.length, stop)) send([lines[i++]]);
        else {
          window.clearInterval(timer);
          reject({
            code: "command",
            message: `The StatefulSet "db" is invalid: spec: Forbidden: updates to statefulset spec for fields other than 'replicas', 'ordinals', 'template', 'updateStrategy', 'persistentVolumeClaimRetentionPolicy' and 'minReadySeconds' are forbidden`,
            detail: null,
          });
        }
      }, 150);
      return () => window.clearInterval(timer);
    });
  }
  for (const o of p.objects.filter((o) => o.change === "removed")) lines.push(`${RESOURCE[o.kind]?.split(".")[0] ?? o.kind.toLowerCase()} "${o.name}" deleted`);
  for (const r of p.restarts) lines.push(`Restarting ${r} so it runs the new image`, `${r.split("/")[0]}.apps/${r.split("/")[1]} restarted`);
  const waiting = is("not-ready") ? ["statefulset/db"] : [];
  for (const o of applied.filter((o) => o.kind === "Deployment" || o.kind === "StatefulSet")) {
    const target = `${o.kind.toLowerCase()}/${o.name}`;
    if (waiting.includes(target)) {
      lines.push(`Waiting for 1 pods to be ready...`, `${target} isn't ready yet: timed out waiting for the condition`);
    } else if (o.kind === "Deployment") {
      lines.push(`Waiting for deployment "${o.name}" rollout to finish: 0 of 1 updated replicas are available...`, `deployment "${o.name}" successfully rolled out`);
    } else {
      lines.push(`partitioned roll out complete: 1 new pods have been updated...`);
    }
  }
  const result: Deployed = { appId: `k8s/${p.namespace}/${p.app}`, context: p.context, namespace: p.namespace, ready: !waiting.length, waiting };
  return job<Deployed>(a.jobId, (resolve) => {
    let i = 0;
    const timer = window.setInterval(() => {
      if (i < lines.length) send([lines[i++]]);
      else {
        window.clearInterval(timer);
        resolve(result);
      }
    }, own ? 120 : 150);
    return () => window.clearInterval(timer);
  });
}

// ───────────── Saving ─────────────

function save(a: Args): Promise<SavedFolder> | SavedFolder {
  const found = appFor(a.file);
  if (!found) return fail("The demo converts the shop and blog apps.", "invalidInput");
  const c = convert(found[1], a.choices as ConvertChoices, (a.context as string | null) ?? null);
  const all = c.files.map((f) => f.path);
  const edited = ["web.yaml", "README.md"].filter((f) => all.includes(f));
  const folder = String(a.folder);
  if (is("held") && edited.length) {
    return a.overwrite ? { folder, written: edited, held: [], same: all.filter((f) => !edited.includes(f)) } : { folder, written: [], held: edited, same: all.filter((f) => !edited.includes(f)) };
  }
  return { folder, written: all, held: [], same: [] };
}

export const handlers: Record<string, Handler> = {
  kube_convert_preview: (a) => {
    const found = appFor(a.file);
    if (is("cant-read")) return fail(`Quayside can't read ${String(a.file)}: The process cannot access the file because it is being used by another process. (os error 32)`, "io");
    if (!found) return fail("The demo converts the shop and blog apps. Other apps convert in Quayside itself.", "invalidInput");
    return new Promise((resolve) => window.setTimeout(() => resolve(convert(found[1], a.choices as ConvertChoices, (a.context as string | null) ?? null)), 120));
  },
  kube_convert_plan: plan,
  kube_convert_deploy: deploy,
  kube_convert_save: save,
};

/** Save as Kustomize Folder's folder picker, answered with a k8s folder beside each app's compose file. */
export const dialogs: Record<string, () => unknown> = Object.fromEntries(
  Object.entries(data.apps).map(([name, app]) => [`Save ${name} as a Kustomize folder`, () => app.variants[0].conversion.file.replace(/[\\/][^\\/]+$/, "") + "\\k8s"]),
);
