/**
 * Registry mirrors (docs/specs/w1-registry-mirrors.md): Settings > Registries > Mirrors, each
 * mirror's health and Test, and each engine's row with Apply. Answered from memory, so adding,
 * moving and removing mirrors, Test, trusting a mirror's certificate and Apply all work.
 *
 * `?policy=` with `{"registries":{"mirrors":{"docker.io":["https://mirror.contoso.com"]}}}` sets and
 * locks Docker Hub's mirrors, as managed settings do; `{"value":{...},"locked":false}` only starts them.
 */
import type { EngineKind } from "../../../src/lib/api";
import type { EngineChange } from "../../../src/lib/engineNetwork";
import type { EngineMirrors, Mirror, MirrorHealth, MirrorRegistry, MirrorReport, MirrorsView, MirrorUsage, SavedRegistry } from "../../../src/lib/mirrors";
import type { CertificateInfo, TestStep } from "../../../src/lib/network";
import { job, sender, type Handler } from "../plumbing";
import { policySection } from "../policy";
import { onLinux, onMac, scenario } from "../world";

const ID = "w1-registry-mirrors";

export const scenarios = {
  [`${ID}-set`]: "Mirrors for Docker Hub and GitHub Container Registry, applied to Docker Engine, with what Quayside's reads found at each.",
  [`${ID}-pending`]: "A Docker Hub mirror that Docker Engine doesn't have yet; Apply shows the change to daemon.json.",
  [`${ID}-desktop`]: "Docker Desktop, which keeps its own mirrors; its row has the setting to paste into its settings.",
  [`${ID}-down`]: "A mirror that can't be reached: reads skip it, and Test says why.",
  [`${ID}-untrusted`]: "A company mirror whose certificate this computer doesn't trust; Test offers to add it.",
};

const is = (name: string) => scenario === `${ID}-${name}`;
const DAY = 24 * 60 * 60 * 1000;
const DISTRO = "Ubuntu-24.04";
const GCR = "https://mirror.gcr.io";
const HARBOR = "https://harbor.contoso.com/dockerhub-proxy";
const GHCR_PROXY = "https://harbor.contoso.com/ghcr-proxy";
const DEAD = "https://cache.contoso.com";
const PRIVATE = "https://registry.corp.contoso.com";

const labels: Record<string, string> = { "docker.io": "Docker Hub", "ghcr.io": "GitHub Container Registry", "quay.io": "Quay", "mcr.microsoft.com": "Microsoft Artifact Registry" };
const labelOf = (upstream: string) => labels[upstream] ?? upstream;

const contosoCa: CertificateInfo = {
  fingerprint: "5b8e2f0d7c9a3e14b6d0c2a8f4e1b7d3a9c5e2f8b0d4a6c1e3f5b7d9a2c4e6f8",
  subject: "Contoso Registry CA",
  issuer: "Contoso Registry CA",
  notBeforeMs: Date.now() - 200 * DAY,
  notAfterMs: Date.now() + 1600 * DAY,
  selfSigned: true,
};
let caTrusted = false;

function initial(): SavedRegistry[] {
  if (is("set")) return [{ upstream: "docker.io", mirrors: [GCR, HARBOR] }, { upstream: "ghcr.io", mirrors: [GHCR_PROXY] }];
  if (is("pending") || is("desktop")) return [{ upstream: "docker.io", mirrors: [GCR] }];
  if (is("down")) return [{ upstream: "docker.io", mirrors: [DEAD, GCR] }];
  if (is("untrusted")) return [{ upstream: "docker.io", mirrors: [PRIVATE] }];
  return [];
}

let saved: SavedRegistry[] = initial();

type Raw = Record<string, unknown>;

/** The policy in `?policy=`'s `registries.mirrors`: a map locks it; `{ value, locked: false }` starts it. */
function managed(): { registries: SavedRegistry[]; locked: boolean } | null {
  const registries = policySection("registries");
  const raw = registries?.mirrors as Raw | undefined;
  if (!raw || typeof raw !== "object") return null;
  const pinned = "value" in raw && typeof raw.value === "object";
  const map = (pinned ? raw.value : raw) as Record<string, string[]>;
  return { registries: Object.entries(map).map(([upstream, mirrors]) => ({ upstream, mirrors: [...mirrors].map(normalize) })), locked: !pinned || raw.locked !== false };
}

let savedOnce = false;

function effective(): (SavedRegistry & { locked: boolean })[] {
  const m = managed();
  const mine = saved.map((r) => ({ ...r, locked: false }));
  if (m?.locked) return [...m.registries.map((r) => ({ ...r, locked: true })), ...mine.filter((r) => !m.registries.some((p) => p.upstream === r.upstream))];
  if (m && !savedOnce && !saved.length) return m.registries.map((r) => ({ ...r, locked: false }));
  return mine;
}

/** Reads the way the backend does, enough for the demo: a scheme added, a trailing slash dropped. */
function normalize(text: string): string {
  const t = text.trim().replace(/\/+$/, "");
  if (/^[a-z]+:\/\//i.test(t)) return t.replace(/^([a-z]+):\/\//i, (_, s: string) => `${s.toLowerCase()}://`);
  return /^(localhost|127\.)/.test(t) ? `http://${t}` : `https://${t}`;
}

function mirrorOf(url: string): Omit<Mirror, "usage"> {
  const parsed = new URL(url);
  const namespace = parsed.pathname.replace(/^\/+|\/+$/g, "") || null;
  return { url, scheme: parsed.protocol === "http:" ? "http" : "https", host: parsed.host, namespace };
}

const now = Date.now();
function usageOf(url: string): MirrorUsage {
  const none: MirrorUsage = { served: 0, passed: 0, lastServedMs: null, problem: null, problemMs: null, skippedUntilMs: null };
  if (is("set") && url === GCR) return { ...none, served: 214, passed: 3, lastServedMs: now - 2 * 60 * 1000 };
  if (is("set") && url === HARBOR) return { ...none, served: 9, passed: 1, lastServedMs: now - 41 * 60 * 1000 };
  if (is("set") && url === GHCR_PROXY) return { ...none, served: 27, lastServedMs: now - 6 * 60 * 1000 };
  if (is("down") && url === DEAD) return { ...none, problem: "Couldn't connect to cache.contoso.com.", problemMs: now - 3 * 60 * 1000, skippedUntilMs: now + 7 * 60 * 1000 };
  if (is("down") && url === GCR) return { ...none, served: 58, lastServedMs: now - 60 * 1000 };
  return none;
}

function view(): MirrorsView {
  const m = managed();
  const registries: MirrorRegistry[] = effective().map((r) => ({
    upstream: r.upstream,
    label: labelOf(r.upstream),
    mirrors: r.mirrors.map((url) => ({ ...mirrorOf(url), usage: usageOf(url) })),
    locked: r.locked,
    source: r.locked ? "HKLM\\SOFTWARE\\Policies\\Quayside" : null,
  }));
  return { registries, policy: m ? { locked: m.locked, source: "HKLM\\SOFTWARE\\Policies\\Quayside" } : null };
}

function healthOf(url: string, upstream: string): MirrorHealth {
  const base = { url, upstream, checkedMs: now };
  if (url === DEAD) return { ...base, health: "down", summary: "Couldn't connect to cache.contoso.com.", latencyMs: null, tls: null };
  if (url === PRIVATE && !caTrusted) return { ...base, health: "down", summary: "registry.corp.contoso.com's certificate was signed by an authority this computer doesn't trust.", latencyMs: null, tls: null };
  if (url.startsWith("http://")) return { ...base, health: "warn", summary: "Answers in 3 ms over plain HTTP.", latencyMs: 3, tls: false };
  const ms = url === GCR ? 38 : url === HARBOR ? 12 : url === GHCR_PROXY ? 14 : 23;
  return { ...base, health: "ok", summary: `Answers in ${ms} ms.`, latencyMs: ms, tls: true };
}

const fail = (message: string) => Promise.reject({ code: "invalidInput", message, detail: null });
const after = <T,>(ms: number, value: () => T) => new Promise<T>((resolve) => window.setTimeout(() => resolve(value()), ms));

/** The checks the backend makes before saving, enough for the demo's flows. */
function check(list: SavedRegistry[]): string | null {
  for (const r of list) {
    for (const m of r.mirrors) {
      const text = m.trim();
      if (!text) return "Enter the mirror's address, such as https://mirror.gcr.io.";
      if (/^[a-z]+:\/\//i.test(text) && !/^https?:\/\//i.test(text)) return `${text.split("://")[0]}:// isn't a registry address. Use https://, or http:// for a mirror without TLS.`;
      if (/:\/\/[^/@]+@/.test(text)) return `A mirror's address can't hold a sign-in, since engines refuse one there. Sign in to ${text.split("@")[1].split("/")[0]} in Settings > Registries instead.`;
      if (/\/v2\/?$/.test(text)) return "Leave /v2 off the address: Quayside and the engines add it.";
    }
    if (new Set(r.mirrors.map(normalize)).size !== r.mirrors.length) {
      const seen = new Set<string>();
      const repeat = r.mirrors.map(normalize).find((m) => (seen.has(m) ? true : (seen.add(m), false)));
      return `${repeat} is already in ${labelOf(r.upstream)}'s list.`;
    }
  }
  return null;
}

// ───────────── Test ─────────────

const step = (id: string, title: string): TestStep => ({ id, title, status: "pending", summary: "", detail: null, elapsedMs: null });

function test(args: Record<string, unknown>) {
  const url = normalize(String(args.url ?? ""));
  const upstream = String(args.upstream ?? "docker.io");
  const send = sender<MirrorReport>(args.onReport);
  const host = mirrorOf(url).host;
  const label = labelOf(upstream);
  const known = upstream === "docker.io";
  const report: MirrorReport = { url, upstream, steps: [step("connect", `Connect to ${host}`), step("api", "Answer the registry API")], verdict: null };
  if (known) report.steps.push(step("serves", `Serve ${label}'s images`));
  const tick = (change: () => void) => {
    change();
    send(JSON.parse(JSON.stringify(report)) as MirrorReport);
  };
  const dead = url === DEAD;
  const untrusted = url === PRIVATE && !caTrusted;
  const missing = host === "pages.contoso.com";
  const signIn = host.startsWith("artifactory.");
  return job<MirrorReport>(args.jobId as string | undefined, (resolve) => {
    const finish = () => {
      report.steps = report.steps.filter((s) => s.status !== "pending");
      resolve(JSON.parse(JSON.stringify(report)) as MirrorReport);
    };
    const timers = [
      window.setTimeout(() => tick(() => (report.steps[0].status = "running")), 60),
      window.setTimeout(() => {
        if (dead || untrusted) {
          tick(() => {
            const s = report.steps[0];
            s.status = "fail";
            s.summary = dead ? `Couldn't connect to ${host}.` : `${host}'s certificate was signed by an authority this computer doesn't trust.`;
            report.verdict = dead
              ? { status: "fail", summary: `Couldn't connect to ${host}.`, fix: "Check your connection. If your network needs a proxy, choose Manual and enter it, or ask for its auto-config address.", action: null, certificate: null }
              : {
                  status: "fail",
                  summary: s.summary,
                  fix: `${contosoCa.subject} signed ${host}'s certificate. Add it, and Quayside trusts it; then apply it to engines in Settings > Network.`,
                  action: "trustCertificate",
                  certificate: { ...contosoCa },
                };
          });
          finish();
          return;
        }
        tick(() => {
          const s = report.steps[0];
          s.status = url.startsWith("http://") ? "warn" : "pass";
          s.elapsedMs = 38;
          s.summary = url.startsWith("http://") ? "Connected over plain HTTP directly." : "Connected over HTTPS directly, and the certificate checks out.";
          if (url.startsWith("http://")) s.detail = "Without TLS, nothing checks who's answering. Quayside and the engines still check every layer against its digest.";
          const api = report.steps[1];
          api.status = missing ? "fail" : "pass";
          api.elapsedMs = 38;
          api.summary = missing ? "Answered /v2/ with 404 Not Found, so it isn't a registry at this address." : "Answers /v2/, and asks reads for a token or a sign-in, as registries do.";
          if (known && !missing) report.steps[2].status = "running";
        });
        if (missing) {
          tick(() => {
            report.verdict = {
              status: "fail",
              summary: "Answered /v2/ with 404 Not Found, so it isn't a registry at this address.",
              fix: "Check the address. Some products serve the registry API on a port or host of its own, apart from their web page.",
              action: null,
              certificate: null,
            };
          });
          finish();
        }
      }, 500),
      window.setTimeout(() => {
        if (dead || untrusted || missing) return;
        tick(() => {
          if (known) {
            const s = report.steps[2];
            s.status = signIn ? "warn" : "pass";
            s.elapsedMs = 212;
            s.summary = signIn ? "Asks for a sign-in to read library/alpine:latest." : "Has library/alpine:latest, sha256:4bcff63911fc.";
          }
          report.verdict = signIn
            ? {
                status: "warn",
                summary: "Asks for a sign-in to read library/alpine:latest.",
                fix: `Sign in to ${host} in Settings > Registries, so Quayside and the engines can read through it.`,
                action: "signIn",
                certificate: null,
              }
            : url.startsWith("http://")
              ? { status: "warn", summary: `${host} works as a mirror of ${label}, over plain HTTP, 38 ms away.`, fix: "Use its https:// address if it has one.", action: null, certificate: null }
              : { status: "pass", summary: `${host} works as a mirror of ${label}, 38 ms away.`, fix: null, action: null, certificate: null };
        });
        finish();
      }, 1100),
    ];
    return () => timers.forEach((t) => window.clearTimeout(t));
  });
}

// ───────────── Engines ─────────────

const row = (engine: EngineKind, name: string, state: EngineMirrors["state"], summary: string, more: Partial<EngineMirrors> = {}): EngineMirrors => ({
  engine,
  name,
  state,
  summary,
  mirrors: null,
  matches: null,
  changes: [],
  restart: false,
  elsewhere: null,
  snippet: null,
  diff: null,
  notes: [],
  ...more,
});

/** The Docker Hub mirrors Docker Engine takes: those at a registry's root. */
function dockerWanted(): string[] {
  const hub = effective().find((r) => r.upstream === "docker.io");
  return (hub?.mirrors ?? []).filter((m) => !mirrorOf(m).namespace).map((m) => mirrorOf(m).url);
}

function dockerNotes(): string[] {
  const notes: string[] = [];
  const hub = effective().find((r) => r.upstream === "docker.io");
  const pathed = (hub?.mirrors ?? []).filter((m) => mirrorOf(m).namespace).map((m) => m.replace(/^https?:\/\//, ""));
  if (pathed.length) notes.push(`Docker Engine takes a mirror only at a registry's root, so ${pathed.join(" and ")} ${pathed.length === 1 ? "is" : "are"} left out. Quayside's own reads and Podman still use ${pathed.length === 1 ? "it" : "them"}.`);
  const others = effective().filter((r) => r.upstream !== "docker.io").map((r) => r.upstream);
  if (others.length) notes.push(`Docker Engine takes mirrors for Docker Hub only, so the mirrors for ${others.join(" and ")} stay with Quayside's own reads and Podman.`);
  return notes;
}

const shown = (urls: string[]) => urls.map((u) => u.replace(/^https:\/\//, "")).join(" and ");
const reloadChange: EngineChange = { kind: "restart", target: "systemctl reload docker", detail: "Docker Engine reads its mirrors again. Running containers keep running." };
const DAEMON_BEFORE = ['{', '  "log-driver": "json-file",', '  "features": { "buildkit": true }', '}'];

/** Whether Apply has run on Docker Engine in this demo, and with which mirrors. */
let dockerApplied: string[] | null = is("set") ? dockerWanted() : null;

function dockerRow(): EngineMirrors {
  const want = dockerWanted();
  const name = `Docker Engine in ${DISTRO}`;
  const has = dockerApplied ?? [];
  const notes = dockerNotes();
  if (!want.length && !has.length) return row("docker", name, "applied", "Docker Engine pulls from Docker Hub directly. Quayside has no Docker Hub mirrors to add.", { mirrors: [] });
  if (has.join() === want.join()) return row("docker", name, "applied", `Docker Engine pulls Docker Hub images through ${shown(want)}, then from Docker Hub itself.`, { mirrors: want.map((m) => `${m}/`), matches: true, notes });
  const lines = want.length
    ? [...DAEMON_BEFORE.slice(0, 2), '  "features": { "buildkit": true },', '  "registry-mirrors": [', ...want.map((m, i) => `    "${m}"${i < want.length - 1 ? "," : ""}`), "  ]", "}"]
    : DAEMON_BEFORE;
  const diff = {
    path: "/etc/docker/daemon.json",
    lines: [
      { kind: "context" as const, old: 1, new: 1, text: DAEMON_BEFORE[0] },
      { kind: "context" as const, old: 2, new: 2, text: DAEMON_BEFORE[1] },
      { kind: "remove" as const, old: 3, new: null, text: DAEMON_BEFORE[2] },
      ...lines.slice(2, -1).map((text, i) => ({ kind: "add" as const, old: null, new: 3 + i, text })),
      { kind: "context" as const, old: 4, new: lines.length, text: "}" },
    ],
  };
  const changes: EngineChange[] = want.length
    ? [
        { kind: "write", target: "/etc/docker/daemon.json", detail: `Sets registry-mirrors to ${want.join(" and ")}. The rest of the file stays as it is.` },
        { kind: "run", target: "dockerd --validate", detail: "Checks the new settings first. Nothing changes if dockerd won't take them." },
        reloadChange,
      ]
    : [{ kind: "write", target: "/etc/docker/daemon.json", detail: "Takes registry-mirrors out. The rest of the file stays as it is." }, reloadChange];
  return row("docker", name, "notApplied", want.length ? `Docker Engine pulls from Docker Hub directly; Quayside uses ${shown(want)}.` : "Quayside's mirrors are still in /etc/docker/daemon.json. Apply takes them out.", {
    mirrors: has.map((m) => `${m}/`),
    matches: false,
    changes,
    diff,
    notes,
  });
}

function desktopRow(): EngineMirrors {
  const want = dockerWanted();
  return row("docker", "Docker Desktop", "readOnly", want.length ? "Docker Desktop pulls from Docker Hub directly. Add Quayside's mirrors to its settings to use them." : "Docker Desktop pulls from Docker Hub directly.", {
    mirrors: [],
    matches: want.length ? false : null,
    elsewhere: "Docker Desktop's Settings > Docker Engine",
    snippet: want.length ? `"registry-mirrors": [\n${want.map((m) => `  "${m}"`).join(",\n")}\n]` : null,
  });
}

const listKey = () => JSON.stringify(effective().map((r) => [r.upstream, r.mirrors]));

function podmanConfRow(): EngineMirrors {
  const list = effective();
  if (!list.length) return row("podman", "Podman", "applied", "Podman pulls from each registry directly. Quayside has no mirrors to add.", { mirrors: [] });
  if (podmanApplied === listKey()) return row("podman", "Podman", "applied", list.length === 1 ? `Podman pulls ${labelOf(list[0].upstream)} images through ${shown(list[0].mirrors)}, then from ${labelOf(list[0].upstream)} itself.` : `Podman pulls ${list.map((r) => labelOf(r.upstream)).join(" and ")} images through Quayside's mirrors first.`, { mirrors: list.find((r) => r.upstream === "docker.io")?.mirrors.map((m) => m.replace(/^https?:\/\//, "")) ?? [], matches: true });
  return row("podman", "Podman", "notApplied", `Podman doesn't have Quayside's mirrors for ${list.map((r) => labelOf(r.upstream)).join(" and ")} yet.`, {
    matches: false,
    changes: [
      {
        kind: "write",
        target: "/home/you/.config/containers/registries.conf.d/quayside-mirrors.conf",
        detail: `Podman pulls ${list.map((r) => `${r.upstream} through ${r.mirrors.map((m) => m.replace(/^https?:\/\//, "")).join(" and ")}`).join(" and ")} first, then from each registry itself.`,
      },
    ],
  });
}

/** The list Podman's file holds after Apply in this demo. */
let podmanApplied: string | null = is("set") ? listKey() : null;

function initialRow(engine: EngineKind): EngineMirrors {
  switch (engine) {
    case "wslc":
      return row("wslc", "WSL Containers", "unsupported", "WSL Containers has no mirror setting: its settings.yaml has none, so it pulls from each registry directly. Quayside's own reads still go through your mirrors.");
    case "apple":
      return row("apple", "Apple Containers", "unsupported", "Apple's container tool has no mirror setting, only a default registry, so it pulls from each registry directly. Quayside's own reads still go through your mirrors.");
    case "windows":
      return row(
        "windows",
        "Windows Containers",
        "unsupported",
        "Quayside can't set the Windows engine's mirrors yet: they go in its daemon.json, in a folder only administrators can change. It pulls from each registry directly. Quayside's own reads still go through your mirrors.",
      );
    case "podman":
      if (onLinux) return podmanConfRow();
      return row("podman", "Podman", "stopped", "Podman machine podman-machine-default is stopped. Start it to check its mirrors.");
    case "docker":
      if (onMac) {
        const want = dockerWanted();
        return row("docker", "Colima", "readOnly", "Colima pulls from Docker Hub directly.", { mirrors: [], matches: want.length ? false : null, elsewhere: "the docker section of colima start --edit", snippet: want.length ? `"registry-mirrors": [\n${want.map((m) => `  "${m}"`).join(",\n")}\n]` : null });
      }
      if (onLinux) {
        const want = dockerWanted();
        return row("docker", "Docker Engine", "readOnly", want.length ? "Docker Engine pulls from Docker Hub directly. Add Quayside's mirrors to its settings to use them." : "Docker Engine pulls from Docker Hub directly.", {
          mirrors: [],
          matches: want.length ? false : null,
          elsewhere: "/etc/docker/daemon.json, then sudo systemctl reload docker",
          snippet: want.length ? `"registry-mirrors": [\n${want.map((m) => `  "${m}"`).join(",\n")}\n]` : null,
        });
      }
      return is("desktop") ? desktopRow() : dockerRow();
  }
}

export const handlers: Record<string, Handler> = {
  registry_mirrors_get: () => view(),
  registry_mirrors_save: (args) => {
    const next = (args.registries as SavedRegistry[]).map((r) => ({ upstream: r.upstream.trim().toLowerCase(), mirrors: r.mirrors.map((m) => m.trim()) }));
    const problem = check(next);
    if (problem) return fail(problem);
    const m = managed();
    if (m?.locked) {
      for (const p of m.registries) {
        const mine = next.find((r) => r.upstream === p.upstream);
        if (!mine || mine.mirrors.map(normalize).join() !== p.mirrors.join()) return fail(`Your organization sets the mirrors for ${labelOf(p.upstream)}, so they can't be changed here.`);
      }
    }
    saved = next
      .filter((r) => !(m?.locked && m.registries.some((p) => p.upstream === r.upstream)))
      .map((r) => ({ upstream: r.upstream === "index.docker.io" ? "docker.io" : r.upstream, mirrors: r.mirrors.map(normalize) }))
      .filter((r) => r.mirrors.length > 0);
    savedOnce = true;
    return view();
  },
  registry_mirrors_health: () => after(300, () => effective().flatMap((r) => r.mirrors.map((url) => healthOf(url, r.upstream)))),
  registry_mirror_test: (args) => test(args),
  registry_mirror_trust: (args) => {
    if (String(args.fingerprint) !== contosoCa.fingerprint) return fail("Test the mirror again: that certificate is no longer the one it shows.");
    caTrusted = true;
    return view();
  },
  registry_mirrors_engine_status: (args) => {
    const engine = args.engine as EngineKind;
    const read = () => (engine === "docker" && !onMac && !onLinux && !is("desktop") ? dockerRow() : initialRow(engine));
    return args.refresh ? after(400, read) : read();
  },
  registry_mirrors_engine_apply: (args) => {
    const engine = args.engine as EngineKind;
    if (engine === "podman" && onLinux) {
      podmanApplied = listKey();
      return after(700, () => podmanConfRow());
    }
    if (engine !== "docker" || onMac || onLinux || is("desktop")) return fail("Quayside can't set this engine's mirrors.");
    dockerApplied = dockerWanted();
    return after(1200, () => dockerRow());
  },
};
