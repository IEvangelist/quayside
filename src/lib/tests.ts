/**
 * Test sessions (src-tauri/src/testsessions, docs/specs/w2-testcontainers.md): what Testcontainers
 * does through Quayside's Docker API endpoint, one session per test run. The backend's
 * `tests://changed` event says when to read again, so the Tests page never polls; it asks the
 * engine once as it opens, and on Check Again, which sessions' containers are still there.
 */
import { listen } from "@tauri-apps/api/event";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Circle, CircleCheck, CircleDashed, CircleMinus, Pause, TriangleExclamationPoint } from "lucide-react";
import { useEffect } from "react";
import type { LampSpec } from "../components/status";
import { call, type EngineKind } from "./api";
import { formatCount, pluralize } from "./format";
import { bindListener } from "./listen";

export type Outcome = "running" | "finished" | "cleanedUp" | "leftBehind" | "unknown";
export type RemovedBy = "test" | "ryuk" | "quayside" | "other";
export type ReadyBy = "healthCheck" | "log" | "wait" | "other";

export interface PortMap {
  port: number;
  protocol: string;
  hostPort?: number;
}

/** One container a session made, with the moments of its life in milliseconds since 1970. */
export interface TestContainer {
  id: string;
  name?: string;
  image?: string;
  ryuk?: boolean;
  created?: number;
  started?: number;
  ready?: number;
  readyBy?: ReadyBy;
  exited?: number;
  exitCode?: number;
  removed?: number;
  removedBy?: RemovedBy;
  /** The removal time is an estimate: Quayside found it gone rather than seeing it go. */
  approx?: boolean;
  ports?: PortMap[];
  /** The trace the tests created it in, from the create request's W3C traceparent, when their client sent one. */
  traceId?: string;
}

export interface SessionView {
  id: string;
  engine: EngineKind | null;
  lang: string | null;
  version: string | null;
  folder: string | null;
  distro: string | null;
  started: number;
  lastSeen: number;
  ended: number | null;
  outcome: Outcome;
  requests: number;
  /** The containers the tests made, Ryuk left out. */
  containers: number;
  /** Of those, the ones still there. */
  left: number;
  ryuk: boolean;
  held: number;
  /** Quayside holds a connection to the session's Ryuk, so it removes nothing yet. */
  ryukHeld: boolean;
  released: boolean;
  images: string[];
}

export interface HoldView {
  container: string;
  name: string | null;
  op: "remove" | "kill" | "stop" | "prune";
  at: number;
  /** The tests still wait for the answer; otherwise Release removes it. */
  waiting: boolean;
}

export interface Binding {
  container: string;
  port: number;
  stable: number;
  target: number;
  state: "starting" | "listening" | "failed";
  reason: string | null;
}

export interface SessionDetail extends SessionView {
  lanes: TestContainer[];
  holds: HoldView[];
  bindings: Binding[];
  now: number;
}

export interface StablePortView {
  image: string;
  containerPort: number;
  hostPort: number;
  /** Containers it listens for now. */
  listening: number;
}

export interface TestsView {
  record: boolean;
  /** Keep Containers' switch. */
  keep: boolean;
  /** Removals are held now: the switch, the Labs flag and recording are all on. */
  keeping: boolean;
  /** `testcontainers-control` is on in Labs. */
  labs: boolean;
  /** The engine runs on this computer, so Ryuk and stable ports are on 127.0.0.1. */
  here: boolean;
  held: number;
  sessions: SessionView[];
  stablePorts: StablePortView[];
  now: number;
}

export const TESTS_EVENT = "tests://changed";
export const TESTS_KEY = ["tests"];
export const FLAG = "testcontainers-control";

export const testsApi = {
  list: () => call<TestsView>("tests_list"),
  session: (id: string) => call<SessionDetail>("tests_session", { id }),
  check: (engine: EngineKind) => call<TestsView>("tests_check", { engine }),
  release: (id: string | null) => call<TestsView>("tests_release", { id }),
  settings: (change: { record?: boolean; keep?: boolean }) => call<TestsView>("tests_settings_set", { record: change.record ?? null, keep: change.keep ?? null }),
  stablePort: (image: string, containerPort: number, hostPort: number | null) => call<TestsView>("tests_stable_port", { image, containerPort, hostPort }),
  clear: () => call<TestsView>("tests_clear"),
  removeLeftovers: (id: string) => call<TestsView>("tests_remove_leftovers", { id }),
};

/** Reads again whenever the backend says sessions changed; nothing polls. */
function useTestsEvent() {
  const client = useQueryClient();
  useEffect(() => bindListener(listen(TESTS_EVENT, () => void client.invalidateQueries({ queryKey: TESTS_KEY })), TESTS_EVENT), [client]);
}

export function useTests() {
  useTestsEvent();
  return useQuery({ queryKey: TESTS_KEY, queryFn: testsApi.list, refetchOnWindowFocus: false });
}

export function useTestSession(id: string) {
  useTestsEvent();
  return useQuery({ queryKey: [...TESTS_KEY, "session", id], queryFn: () => testsApi.session(id), refetchOnWindowFocus: false });
}

// ───────────── Words ─────────────

interface Language {
  name: string;
  /** The short mark in the language's icon well. */
  mark: string;
  /** One of the eight service colors. */
  color: number;
}

const LANGUAGES: Record<string, Language> = {
  java: { name: "Java", mark: "Jv", color: 3 },
  go: { name: "Go", mark: "Go", color: 1 },
  dotnet: { name: ".NET", mark: ".N", color: 5 },
  node: { name: "Node.js", mark: "JS", color: 2 },
  python: { name: "Python", mark: "Py", color: 0 },
  rust: { name: "Rust", mark: "Rs", color: 4 },
  ruby: { name: "Ruby", mark: "Rb", color: 6 },
};

export function language(lang: string | null | undefined): Language {
  if (lang && Object.hasOwn(LANGUAGES, lang)) return LANGUAGES[lang];
  return { name: lang ? lang.charAt(0).toUpperCase() + lang.slice(1) : "Testcontainers", mark: lang ? lang.slice(0, 2) : "Tc", color: 7 };
}

/** "Testcontainers for Java 1.21.3". */
export function library(s: Pick<SessionView, "lang" | "version">): string {
  const name = s.lang ? `Testcontainers for ${language(s.lang).name}` : "Testcontainers";
  return s.version ? `${name} ${s.version}` : name;
}

/** The last part of a folder, which names the project: "orders" for C:\src\orders. */
export function folderName(folder: string | null | undefined): string | null {
  if (!folder) return null;
  const parts = folder.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] ?? folder;
}

/** What a session is called: its folder, or its library and the start of its ID. */
export function sessionTitle(s: Pick<SessionView, "folder" | "lang" | "id">): string {
  return folderName(s.folder) ?? `${language(s.lang).name} session ${s.id.slice(0, 8)}`;
}

/** A session's state as a lamp: kept wins over running, since it says why nothing ends. */
export function sessionLamp(s: Pick<SessionView, "outcome" | "held" | "ryukHeld">): LampSpec {
  if (s.held > 0 || s.ryukHeld) return { tone: "info", label: "Kept", icon: Pause };
  switch (s.outcome) {
    case "running":
      return { tone: "ok", label: "Running", icon: Circle, filled: true };
    case "finished":
      return { tone: "ok", label: "Finished", icon: CircleCheck };
    case "cleanedUp":
      return { tone: "idle", label: "Cleaned up", icon: CircleMinus };
    case "leftBehind":
      return { tone: "warn", label: "Left behind", icon: TriangleExclamationPoint };
    default:
      return { tone: "idle", label: "Unknown", icon: CircleDashed };
  }
}

/** What the outcome means, in a sentence. `held` says what Keep Containers holds first, when it holds anything. */
export function outcomeText(s: SessionView, held = true): string {
  if (held && s.held > 0) return `Keep Containers holds ${pluralize(s.held, "removal")}. The tests wait until you release them.`;
  if (held && s.ryukHeld) return "Keep Containers holds Ryuk, so the containers stay after the tests finish.";
  switch (s.outcome) {
    case "running":
      return "The tests are still running.";
    case "finished":
      return "The tests removed every container they made.";
    case "cleanedUp":
      return s.ryuk ? "Ryuk removed what the tests left once they were done." : "Something other than the tests removed what they left.";
    case "leftBehind":
      return `${pluralize(s.left, "container")} ${s.left === 1 ? "is" : "are"} still there after the tests ended.`;
    default:
      return "Written by a newer Quayside.";
  }
}

/** A length of time: "0.4 s", "12 s", "2 min 5 s", "1 h 3 min". */
export function formatSpan(ms: number): string {
  const s = Math.max(0, ms) / 1000;
  if (s < 10) return `${(Math.round(s * 10) / 10).toLocaleString()} s`;
  if (s < 60) return `${Math.round(s)} s`;
  const minutes = Math.floor(s / 60);
  if (minutes < 60) {
    const rest = Math.round(s - minutes * 60);
    return rest ? `${minutes} min ${rest} s` : `${minutes} min`;
  }
  const hours = Math.floor(minutes / 60);
  const rest = minutes - hours * 60;
  return rest ? `${hours} h ${rest} min` : `${hours} h`;
}

/** How long a session ran, or has so far. */
export function duration(s: Pick<SessionView, "started" | "ended" | "lastSeen">, now: number): number {
  return (s.ended ?? Math.max(now, s.lastSeen)) - s.started;
}

export function heldText(s: Pick<SessionView, "held" | "ryukHeld">): string {
  const parts = [s.held > 0 ? pluralize(s.held, "removal") + " held" : null, s.ryukHeld ? "Ryuk waits" : null].filter(Boolean);
  return parts.join(" · ");
}

// ───────────── The swimlane ─────────────

/** A moment in a container's life, as a lamp on its lane. */
export interface Mark {
  kind: "created" | "started" | "ready" | "exited" | "removed";
  at: number;
  /** Across the lane, 0 to 100. */
  x: number;
  label: string;
}

/** A stretch of a container's life between two marks. */
export interface Stretch {
  kind: "creating" | "starting" | "up" | "stopped";
  from: number;
  to: number;
}

export interface Lane {
  container: TestContainer;
  name: string;
  marks: Mark[];
  stretches: Stretch[];
  /** Still there when the lane ends: running, or left behind. */
  open: boolean;
  /** For screen readers: the whole lane in a sentence. */
  summary: string;
}

const REMOVED_BY: Record<RemovedBy, string> = { test: "by the tests", ryuk: "by Ryuk", quayside: "by Quayside", other: "by something else" };

export function readyWord(c: TestContainer): string {
  return c.readyBy === "healthCheck" ? "Healthy" : "Ready";
}

function markLabel(kind: Mark["kind"], c: TestContainer): string {
  switch (kind) {
    case "created":
      return "Created";
    case "started":
      return "Started";
    case "ready":
      return c.readyBy === "healthCheck" ? "Healthy: its health check passed" : c.readyBy === "log" ? "Ready: the tests saw the log line they waited for" : "Ready: the tests stopped checking on it and moved on";
    case "exited":
      return c.exitCode != null ? `Exited with code ${c.exitCode}` : "Stopped";
    case "removed":
      return `Removed ${REMOVED_BY[c.removedBy ?? "other"]}${c.approx ? ", about then" : ""}`;
  }
}

/** The span the lanes share: from the first thing that happened to the end, or now while running. */
export function span(lanes: TestContainer[], session: Pick<SessionView, "started" | "ended" | "lastSeen">, now: number): { from: number; to: number } {
  const times = lanes.flatMap((c) => [c.created, c.started, c.ready, c.exited, c.removed]).filter((t): t is number => t != null);
  const from = Math.min(session.started, ...times);
  const to = Math.max(from + 1, session.ended ?? Math.max(now, session.lastSeen), ...times);
  return { from, to };
}

export function lanes(containers: TestContainer[], session: Pick<SessionView, "started" | "ended" | "lastSeen">, now: number): { from: number; to: number; lanes: Lane[] } {
  const { from, to } = span(containers, session, now);
  const x = (t: number) => Math.min(100, Math.max(0, ((t - from) / (to - from)) * 100));
  const out = containers.map((c): Lane => {
    const marks: Mark[] = [];
    for (const kind of ["created", "started", "ready", "exited", "removed"] as const) {
      const at = c[kind];
      if (at != null && !(kind === "exited" && c.removed != null && c.removed - at < 50)) marks.push({ kind, at, x: x(at), label: markLabel(kind, c) });
    }
    const end = c.removed ?? to;
    const stretches: Stretch[] = [];
    const push = (kind: Stretch["kind"], a: number | undefined, b: number | undefined) => {
      if (a != null && b != null && b > a) stretches.push({ kind, from: x(a), to: x(b) });
    };
    push("creating", c.created, c.started ?? c.removed);
    push("starting", c.started, c.ready ?? c.exited ?? end);
    push("up", c.ready, c.exited ?? end);
    push("stopped", c.exited, end);
    const name = c.ryuk ? "Ryuk" : (c.name ?? c.id.slice(0, 12));
    const said = marks.map((m) => {
      const word = m.label.split(":")[0];
      return `${word.charAt(0).toLowerCase()}${word.slice(1)} at ${formatSpan(m.at - from)}`;
    });
    const summary = `${name}${c.image && !c.ryuk ? `, ${c.image}` : ""}: ${said.join(", ") || "nothing recorded yet"}${c.removed == null ? ", still there" : ""}.`;
    return { container: c, name, marks, stretches, open: c.removed == null, summary };
  });
  return { from, to, lanes: out };
}

const STEPS = [100, 250, 500, 1_000, 2_000, 5_000, 10_000, 15_000, 30_000, 60_000, 120_000, 300_000, 600_000, 900_000, 1_800_000, 3_600_000];

/** Times along the axis, at a round step that gives at most `most` of them. */
export function ticks(length: number, most = 6): { at: number; x: number; label: string }[] {
  const step = STEPS.find((s) => length / s <= most) ?? STEPS[STEPS.length - 1];
  const out = [];
  for (let at = 0; at <= length; at += step) out.push({ at, x: (at / length) * 100, label: at === 0 ? "0 s" : formatSpan(at) });
  return out;
}

/** How long a container took to be ready after it started, when Quayside knows. */
export function readyIn(c: TestContainer): number | null {
  return c.started != null && c.ready != null ? Math.max(0, c.ready - c.started) : null;
}

/** An image's repository and tag as stable port rules compare them (src-tauri/src/testsessions/ports.rs). */
function reference(image: string): [string, string | null] {
  const name = image.trim().split("@")[0].toLowerCase();
  const colon = name.lastIndexOf(":");
  const [repo, tag] = colon > -1 && !name.slice(colon + 1).includes("/") ? [name.slice(0, colon), name.slice(colon + 1)] : [name, null];
  return [repo.replace(/^(index\.)?docker\.io\//, "").replace(/^library\//, ""), tag];
}

/** Whether a container's image is a rule's: the same repository, and tag when the rule names one. */
export function imageMatches(rule: string, image: string): boolean {
  const [ruleRepo, ruleTag] = reference(rule);
  const [repo, tag] = reference(image);
  return ruleRepo !== "" && ruleRepo === repo && (ruleTag == null || ruleTag === tag);
}

/** "3 containers · 212 requests". */
export function countsText(s: Pick<SessionView, "containers" | "requests">): string {
  return `${pluralize(s.containers, "container")} · ${formatCount(s.requests)} ${s.requests === 1 ? "request" : "requests"}`;
}
