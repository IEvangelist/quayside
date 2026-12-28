/**
 * Will this app run on that engine? (docs/specs/w2-portability.md): each app's report, as
 * `app_portability` gives it, and the fixes Quayside makes to a compose file, answered from memory
 * so Make Change and Undo work in the demo. The reports and diffs below are what the Rust check
 * gives for the demo's compose files on a Windows PC with an x64 processor.
 *
 * ?scenario=w2-portability-blockers adds `init: true` to the shop's worker, which WSL Containers
 * refuses; the demo starts on WSL Containers, so switching to Docker Engine and back asks first.
 */
import type { PortabilityFixPreview, PortabilityReport } from "../../../src/lib/portability";
import type { Handler } from "../plumbing";
import { BLOG_FILE, scenario, SHOP_FILE } from "../world";

const id = "w2-portability";
export const scenarios = {
  [`${id}-blockers`]: "The shop's worker asks for init: true, which WSL Containers refuses: a blocker Quayside can fix, and switching back to WSL Containers asks first.",
  [`${id}-error`]: "Quayside can't read the shop's compose file, so its report says why.",
};
const is = (name: string) => scenario === `${id}-${name}`;

/** Where Move's demo plan says its app lives. */
export const STOREFRONT_FILE = "C:\\src\\storefront\\compose.yaml";

// ───────────── What the check gives (generated from portability::project) ─────────────

/** The shop app as world.ts writes it. */
const SHOP: PortabilityReport = {"kind":"app","name":"shop","file":"C:\\Users\\dev\\src\\shop\\compose.yaml","engines":[{"engine":"wslc","here":true,"status":"ready","counts":{"blockers":0,"issues":0,"unchecked":0,"notes":1},"findings":[{"key":"port-default","verdict":"note","services":["web","api"],"title":"web and api publish ports without an address","detail":"web publishes 8080. api publishes 3000. WSL Containers picks the addresses it opens the port on; the Ports page shows them once the app runs.","fix":"Publish ports 8080 and 3000 on 127.0.0.1, so they open on this computer only, on every engine.","snippet":"ports:\n  - \"127.0.0.1:8080:80\"","fixes":["loopback:web","loopback:api"],"fixTitle":"Publish the ports of web and api on 127.0.0.1"}]},{"engine":"docker","here":true,"status":"ready","counts":{"blockers":0,"issues":0,"unchecked":0,"notes":1},"findings":[{"key":"port-default","verdict":"note","services":["web","api"],"title":"web and api publish ports without an address","detail":"web publishes 8080. api publishes 3000. Docker Engine opens the port on every address it has (0.0.0.0).","fix":"Publish ports 8080 and 3000 on 127.0.0.1, so they open on this computer only, on every engine.","snippet":"ports:\n  - \"127.0.0.1:8080:80\"","fixes":["loopback:web","loopback:api"],"fixTitle":"Publish the ports of web and api on 127.0.0.1"}]},{"engine":"podman","here":true,"status":"unchecked","counts":{"blockers":0,"issues":0,"unchecked":1,"notes":1},"findings":[{"key":"limits","verdict":"unchecked","services":["api"],"title":"api has memory or CPU limits","detail":"Podman applies them on a rootful machine, or rootless with cgroup controllers delegated; Settings > Engines says which this one is.","fix":"If Podman refuses them, turn on Rootful in Settings > Engines."},{"key":"port-default","verdict":"note","services":["web","api"],"title":"web and api publish ports without an address","detail":"web publishes 8080. api publishes 3000. Podman opens the port on every address it has (0.0.0.0).","fix":"Publish ports 8080 and 3000 on 127.0.0.1, so they open on this computer only, on every engine.","snippet":"ports:\n  - \"127.0.0.1:8080:80\"","fixes":["loopback:web","loopback:api"],"fixTitle":"Publish the ports of web and api on 127.0.0.1"}]},{"engine":"apple","here":false,"status":"blockers","counts":{"blockers":1,"issues":2,"unchecked":1,"notes":2},"findings":[{"key":"health-gate","verdict":"blocker","services":["api","worker"],"title":"api and worker wait for cache and db to be healthy","detail":"api and worker wait for cache and db to be healthy. Apple's containers never report healthy, so what waits for that doesn't start.","fix":"Have api and worker wait for cache and db to start instead, or run the app on WSL Containers, Docker Engine or Podman.","snippet":"depends_on:\n  cache:\n    condition: service_started\n  db:\n    condition: service_started"},{"key":"restart","verdict":"issue","services":["web","api","worker","db","cache"],"title":"web, api, worker, db and cache set a restart policy","detail":"web, api, worker, db and cache set restart: unless-stopped. Apple's containers don't restart on their own, so Quayside leaves the policy off.","fix":"Start web, api, worker, db and cache again yourself after they stop, or run the app on WSL Containers, Docker Engine or Podman."},{"key":"healthcheck","verdict":"issue","services":["api","db","cache"],"title":"api, db and cache have a health check","detail":"Apple's containers run no health checks, so Quayside leaves it off.","fix":"Keep it for the engines that run it, and on this one check the service by its logs or its port instead."},{"key":"names","verdict":"unchecked","services":["web","api","worker","db","cache"],"title":"Services find each other by name","detail":"web, api, worker, db and cache reach each other by service name. Apple's containers find each other by name only under a DNS domain; whether that Mac has one isn't checked.","fix":"Set up a DNS domain for Apple's containers, as Apple's networking guide describes: a [dns] domain in ~/.config/container/config.toml, then sudo container system dns create."},{"key":"port-default","verdict":"note","services":["web","api"],"title":"web and api publish ports without an address","detail":"web publishes 8080. api publishes 3000. Apple's containers pick the addresses they open the port on; the Ports page shows them once the app runs.","fix":"Publish ports 8080 and 3000 on 127.0.0.1, so they open on this computer only, on every engine.","snippet":"ports:\n  - \"127.0.0.1:8080:80\"","fixes":["loopback:web","loopback:api"],"fixTitle":"Publish the ports of web and api on 127.0.0.1"},{"key":"fractional-cpus","verdict":"note","services":["api"],"title":"api asks for part of a CPU","detail":"api sets cpus: 1.5. Apple's containers get whole CPUs, so a fraction rounds up.","fix":"Ask for whole CPUs to get the same on every engine."}],"caveat":"Apple's containers run on Macs with Apple silicon, so this is what such a Mac would find. Quayside's facts about Apple's containers come from its own code and GitHub's macOS runner, which can't start them; they haven't run on a Mac that boots VMs yet."}],"rows":[{"key":"restart","setting":"restart","services":["web","api","worker","db","cache"],"verdicts":["works","works","works","issue"]},{"key":"healthcheck","setting":"healthcheck","services":["api","db","cache"],"verdicts":["works","works","works","issue"]},{"key":"health-gate","setting":"depends_on with condition: service_healthy","services":["api","worker"],"verdicts":["works","works","works","blocker"]},{"key":"port-default","setting":"ports without an address","services":["web","api"],"verdicts":["note","note","note","note"]},{"key":"limits","setting":"Memory and CPU limits","services":["api"],"verdicts":["works","works","unchecked","works"]},{"key":"fractional-cpus","setting":"cpus with a fraction","services":["api"],"verdicts":["works","works","works","note"]},{"key":"names","setting":"Services that reach each other by name","services":["web","api","worker","db","cache"],"verdicts":["works","works","works","unchecked"]}],"checked":29,"tookUs":426};

/** The shop with `init: true` on worker (?scenario=w2-portability-blockers). */
const BLOCKED: PortabilityReport = {"kind":"app","name":"shop","file":"C:\\Users\\dev\\src\\shop\\compose.yaml","engines":[{"engine":"wslc","here":true,"status":"blockers","counts":{"blockers":1,"issues":0,"unchecked":0,"notes":1},"findings":[{"key":"init","verdict":"blocker","services":["worker"],"title":"worker asks for an init process","detail":"WSL Containers can't run an init process in a container.","fix":"Remove init: true; most programs run fine as a container's first process, or run the app on Docker Engine, Podman or Apple Containers.","fixes":["remove:worker:init"],"fixTitle":"Remove init: true from worker"},{"key":"port-default","verdict":"note","services":["web","api"],"title":"web and api publish ports without an address","detail":"web publishes 8080. api publishes 3000. WSL Containers picks the addresses it opens the port on; the Ports page shows them once the app runs.","fix":"Publish ports 8080 and 3000 on 127.0.0.1, so they open on this computer only, on every engine.","snippet":"ports:\n  - \"127.0.0.1:8080:80\"","fixes":["loopback:web","loopback:api"],"fixTitle":"Publish the ports of web and api on 127.0.0.1"}]},{"engine":"docker","here":true,"status":"ready","counts":{"blockers":0,"issues":0,"unchecked":0,"notes":1},"findings":[{"key":"port-default","verdict":"note","services":["web","api"],"title":"web and api publish ports without an address","detail":"web publishes 8080. api publishes 3000. Docker Engine opens the port on every address it has (0.0.0.0).","fix":"Publish ports 8080 and 3000 on 127.0.0.1, so they open on this computer only, on every engine.","snippet":"ports:\n  - \"127.0.0.1:8080:80\"","fixes":["loopback:web","loopback:api"],"fixTitle":"Publish the ports of web and api on 127.0.0.1"}]},{"engine":"podman","here":true,"status":"unchecked","counts":{"blockers":0,"issues":0,"unchecked":1,"notes":1},"findings":[{"key":"limits","verdict":"unchecked","services":["api"],"title":"api has memory or CPU limits","detail":"Podman applies them on a rootful machine, or rootless with cgroup controllers delegated; Settings > Engines says which this one is.","fix":"If Podman refuses them, turn on Rootful in Settings > Engines."},{"key":"port-default","verdict":"note","services":["web","api"],"title":"web and api publish ports without an address","detail":"web publishes 8080. api publishes 3000. Podman opens the port on every address it has (0.0.0.0).","fix":"Publish ports 8080 and 3000 on 127.0.0.1, so they open on this computer only, on every engine.","snippet":"ports:\n  - \"127.0.0.1:8080:80\"","fixes":["loopback:web","loopback:api"],"fixTitle":"Publish the ports of web and api on 127.0.0.1"}]},{"engine":"apple","here":false,"status":"blockers","counts":{"blockers":1,"issues":2,"unchecked":1,"notes":2},"findings":[{"key":"health-gate","verdict":"blocker","services":["api","worker"],"title":"api and worker wait for cache and db to be healthy","detail":"api and worker wait for cache and db to be healthy. Apple's containers never report healthy, so what waits for that doesn't start.","fix":"Have api and worker wait for cache and db to start instead, or run the app on WSL Containers, Docker Engine or Podman.","snippet":"depends_on:\n  cache:\n    condition: service_started\n  db:\n    condition: service_started"},{"key":"restart","verdict":"issue","services":["web","api","worker","db","cache"],"title":"web, api, worker, db and cache set a restart policy","detail":"web, api, worker, db and cache set restart: unless-stopped. Apple's containers don't restart on their own, so Quayside leaves the policy off.","fix":"Start web, api, worker, db and cache again yourself after they stop, or run the app on WSL Containers, Docker Engine or Podman."},{"key":"healthcheck","verdict":"issue","services":["api","db","cache"],"title":"api, db and cache have a health check","detail":"Apple's containers run no health checks, so Quayside leaves it off.","fix":"Keep it for the engines that run it, and on this one check the service by its logs or its port instead."},{"key":"names","verdict":"unchecked","services":["web","api","worker","db","cache"],"title":"Services find each other by name","detail":"web, api, worker, db and cache reach each other by service name. Apple's containers find each other by name only under a DNS domain; whether that Mac has one isn't checked.","fix":"Set up a DNS domain for Apple's containers, as Apple's networking guide describes: a [dns] domain in ~/.config/container/config.toml, then sudo container system dns create."},{"key":"port-default","verdict":"note","services":["web","api"],"title":"web and api publish ports without an address","detail":"web publishes 8080. api publishes 3000. Apple's containers pick the addresses they open the port on; the Ports page shows them once the app runs.","fix":"Publish ports 8080 and 3000 on 127.0.0.1, so they open on this computer only, on every engine.","snippet":"ports:\n  - \"127.0.0.1:8080:80\"","fixes":["loopback:web","loopback:api"],"fixTitle":"Publish the ports of web and api on 127.0.0.1"},{"key":"fractional-cpus","verdict":"note","services":["api"],"title":"api asks for part of a CPU","detail":"api sets cpus: 1.5. Apple's containers get whole CPUs, so a fraction rounds up.","fix":"Ask for whole CPUs to get the same on every engine."}],"caveat":"Apple's containers run on Macs with Apple silicon, so this is what such a Mac would find. Quayside's facts about Apple's containers come from its own code and GitHub's macOS runner, which can't start them; they haven't run on a Mac that boots VMs yet."}],"rows":[{"key":"init","setting":"init: true","services":["worker"],"verdicts":["blocker","works","works","works"]},{"key":"restart","setting":"restart","services":["web","api","worker","db","cache"],"verdicts":["works","works","works","issue"]},{"key":"healthcheck","setting":"healthcheck","services":["api","db","cache"],"verdicts":["works","works","works","issue"]},{"key":"health-gate","setting":"depends_on with condition: service_healthy","services":["api","worker"],"verdicts":["works","works","works","blocker"]},{"key":"port-default","setting":"ports without an address","services":["web","api"],"verdicts":["note","note","note","note"]},{"key":"limits","setting":"Memory and CPU limits","services":["api"],"verdicts":["works","works","unchecked","works"]},{"key":"fractional-cpus","setting":"cpus with a fraction","services":["api"],"verdicts":["works","works","works","note"]},{"key":"names","setting":"Services that reach each other by name","services":["web","api","worker","db","cache"],"verdicts":["works","works","works","unchecked"]}],"checked":29,"tookUs":616};

/** The blog app. */
const BLOG: PortabilityReport = {"kind":"app","name":"blog","file":"C:\\Users\\dev\\src\\blog\\docker-compose.yml","engines":[{"engine":"wslc","here":true,"status":"ready","counts":{"blockers":0,"issues":0,"unchecked":0,"notes":1},"findings":[{"key":"port-default","verdict":"note","services":["ghost"],"title":"ghost publishes ports without an address","detail":"ghost publishes 2368. WSL Containers picks the addresses it opens the port on; the Ports page shows them once the app runs.","fix":"Publish port 2368 on 127.0.0.1, so it opens on this computer only, on every engine.","snippet":"ports:\n  - \"127.0.0.1:2368:2368\"","fixes":["loopback:ghost"],"fixTitle":"Publish ghost's ports on 127.0.0.1"}]},{"engine":"docker","here":true,"status":"ready","counts":{"blockers":0,"issues":0,"unchecked":0,"notes":1},"findings":[{"key":"port-default","verdict":"note","services":["ghost"],"title":"ghost publishes ports without an address","detail":"ghost publishes 2368. Docker Engine opens the port on every address it has (0.0.0.0).","fix":"Publish port 2368 on 127.0.0.1, so it opens on this computer only, on every engine.","snippet":"ports:\n  - \"127.0.0.1:2368:2368\"","fixes":["loopback:ghost"],"fixTitle":"Publish ghost's ports on 127.0.0.1"}]},{"engine":"podman","here":true,"status":"ready","counts":{"blockers":0,"issues":0,"unchecked":0,"notes":1},"findings":[{"key":"port-default","verdict":"note","services":["ghost"],"title":"ghost publishes ports without an address","detail":"ghost publishes 2368. Podman opens the port on every address it has (0.0.0.0).","fix":"Publish port 2368 on 127.0.0.1, so it opens on this computer only, on every engine.","snippet":"ports:\n  - \"127.0.0.1:2368:2368\"","fixes":["loopback:ghost"],"fixTitle":"Publish ghost's ports on 127.0.0.1"}]},{"engine":"apple","here":false,"status":"blockers","counts":{"blockers":1,"issues":1,"unchecked":1,"notes":1},"findings":[{"key":"health-gate","verdict":"blocker","services":["ghost"],"title":"ghost waits for mysql to be healthy","detail":"ghost waits for mysql to be healthy. Apple's containers never report healthy, so what waits for that doesn't start.","fix":"Have ghost wait for mysql to start instead, or run the app on WSL Containers, Docker Engine or Podman.","snippet":"depends_on:\n  mysql:\n    condition: service_started"},{"key":"healthcheck","verdict":"issue","services":["mysql"],"title":"mysql has a health check","detail":"Apple's containers run no health checks, so Quayside leaves it off.","fix":"Keep it for the engines that run it, and on this one check the service by its logs or its port instead."},{"key":"names","verdict":"unchecked","services":["ghost","mysql"],"title":"Services find each other by name","detail":"ghost and mysql reach each other by service name. Apple's containers find each other by name only under a DNS domain; whether that Mac has one isn't checked.","fix":"Set up a DNS domain for Apple's containers, as Apple's networking guide describes: a [dns] domain in ~/.config/container/config.toml, then sudo container system dns create."},{"key":"port-default","verdict":"note","services":["ghost"],"title":"ghost publishes ports without an address","detail":"ghost publishes 2368. Apple's containers pick the addresses they open the port on; the Ports page shows them once the app runs.","fix":"Publish port 2368 on 127.0.0.1, so it opens on this computer only, on every engine.","snippet":"ports:\n  - \"127.0.0.1:2368:2368\"","fixes":["loopback:ghost"],"fixTitle":"Publish ghost's ports on 127.0.0.1"}],"caveat":"Apple's containers run on Macs with Apple silicon, so this is what such a Mac would find. Quayside's facts about Apple's containers come from its own code and GitHub's macOS runner, which can't start them; they haven't run on a Mac that boots VMs yet."}],"rows":[{"key":"healthcheck","setting":"healthcheck","services":["mysql"],"verdicts":["works","works","works","issue"]},{"key":"health-gate","setting":"depends_on with condition: service_healthy","services":["ghost"],"verdicts":["works","works","works","blocker"]},{"key":"port-default","setting":"ports without an address","services":["ghost"],"verdicts":["note","note","note","note"]},{"key":"names","setting":"Services that reach each other by name","services":["ghost","mysql"],"verdicts":["works","works","works","unchecked"]}],"checked":29,"tookUs":450};

/** The standalone Aspire dashboard, checked for a move. */
const DASHBOARD: PortabilityReport = {"kind":"container","name":"aspire-dashboard","engines":[{"engine":"wslc","here":true,"status":"ready","counts":{"blockers":0,"issues":0,"unchecked":0,"notes":1},"findings":[{"key":"port-default","verdict":"note","services":["aspire-dashboard"],"title":"aspire-dashboard publishes ports without an address","detail":"aspire-dashboard publishes 4317, 18888. WSL Containers picks the addresses it opens the port on; the Ports page shows them once the app runs.","fix":"Publish ports 4317 and 18888 on 127.0.0.1, so they open on this computer only, on every engine.","snippet":"ports:\n  - \"127.0.0.1:4317:18889\""}]},{"engine":"docker","here":true,"status":"ready","counts":{"blockers":0,"issues":0,"unchecked":0,"notes":1},"findings":[{"key":"port-default","verdict":"note","services":["aspire-dashboard"],"title":"aspire-dashboard publishes ports without an address","detail":"aspire-dashboard publishes 4317, 18888. Docker Engine opens the port on every address it has (0.0.0.0).","fix":"Publish ports 4317 and 18888 on 127.0.0.1, so they open on this computer only, on every engine.","snippet":"ports:\n  - \"127.0.0.1:4317:18889\""}]},{"engine":"podman","here":true,"status":"ready","counts":{"blockers":0,"issues":0,"unchecked":0,"notes":1},"findings":[{"key":"port-default","verdict":"note","services":["aspire-dashboard"],"title":"aspire-dashboard publishes ports without an address","detail":"aspire-dashboard publishes 4317, 18888. Podman opens the port on every address it has (0.0.0.0).","fix":"Publish ports 4317 and 18888 on 127.0.0.1, so they open on this computer only, on every engine.","snippet":"ports:\n  - \"127.0.0.1:4317:18889\""}]},{"engine":"apple","here":false,"status":"issues","counts":{"blockers":0,"issues":1,"unchecked":0,"notes":1},"findings":[{"key":"restart","verdict":"issue","services":["aspire-dashboard"],"title":"aspire-dashboard sets a restart policy","detail":"aspire-dashboard sets restart: always. Apple's containers don't restart on their own, so Quayside leaves the policy off.","fix":"Start aspire-dashboard again yourself after it stops, or run it on WSL Containers, Docker Engine or Podman."},{"key":"port-default","verdict":"note","services":["aspire-dashboard"],"title":"aspire-dashboard publishes ports without an address","detail":"aspire-dashboard publishes 4317, 18888. Apple's containers pick the addresses they open the port on; the Ports page shows them once the app runs.","fix":"Publish ports 4317 and 18888 on 127.0.0.1, so they open on this computer only, on every engine.","snippet":"ports:\n  - \"127.0.0.1:4317:18889\""}],"caveat":"Apple's containers run on Macs with Apple silicon, so this is what such a Mac would find. Quayside's facts about Apple's containers come from its own code and GitHub's macOS runner, which can't start them; they haven't run on a Mac that boots VMs yet."}],"rows":[{"key":"restart","setting":"restart","services":["aspire-dashboard"],"verdicts":["works","works","works","issue"]},{"key":"port-default","setting":"ports without an address","services":["aspire-dashboard"],"verdicts":["note","note","note","note"]}],"checked":29,"tookUs":188};

/** Removing worker's `init: true`. */
const INIT_PREVIEW: PortabilityFixPreview = {"file":"C:\\Users\\dev\\src\\shop\\compose.yaml","hash":"0c89e394af3edf33","fixes":[{"id":"remove:worker:init","title":"Remove init: true from worker"}],"diff":[{"kind":"context","old":59,"new":59,"text":"    build: ./worker"},{"kind":"context","old":60,"new":60,"text":"    image: shop-worker:latest"},{"kind":"remove","old":61,"new":null,"text":"    init: true"},{"kind":"context","old":62,"new":61,"text":"    environment:"},{"kind":"context","old":63,"new":62,"text":"      DATABASE_URL: postgres://shop:shop@db:5432/shop"}]};

/** Publishing web's and api's ports on 127.0.0.1. */
const LOOPBACK_PREVIEW: PortabilityFixPreview = {"file":"C:\\Users\\dev\\src\\shop\\compose.yaml","hash":"201b6d52adf00f7b","fixes":[{"id":"loopback:web","title":"Publish web's ports on 127.0.0.1"},{"id":"loopback:api","title":"Publish api's ports on 127.0.0.1"}],"diff":[{"kind":"context","old":5,"new":5,"text":"    image: nginx:1.29-alpine"},{"kind":"context","old":6,"new":6,"text":"    ports:"},{"kind":"remove","old":7,"new":null,"text":"      - \"8080:80\""},{"kind":"add","old":null,"new":7,"text":"      - \"127.0.0.1:8080:80\""},{"kind":"context","old":8,"new":8,"text":"    volumes:"},{"kind":"context","old":9,"new":9,"text":"      - ./web/nginx.conf:/etc/nginx/conf.d/default.conf:ro"},{"kind":"gap","old":null,"new":null,"text":""},{"kind":"context","old":24,"new":24,"text":"    image: shop-api:latest"},{"kind":"context","old":25,"new":25,"text":"    ports:"},{"kind":"remove","old":26,"new":null,"text":"      - \"3000:3000\""},{"kind":"add","old":null,"new":26,"text":"      - \"127.0.0.1:3000:3000\""},{"kind":"context","old":27,"new":27,"text":"    environment:"},{"kind":"context","old":28,"new":28,"text":"      DATABASE_URL: postgres://shop:shop@db:5432/shop"}]};

// ───────────── State ─────────────

let initFixed = false;
let loopbackFixed = false;
let undoCount = 0;
/** What each undo token puts back. */
const undos = new Map<string, { title: string; undo: () => void }>();

const clone = <T>(value: T): T => structuredClone(value);
const fail = (code: string, message: string) => Promise.reject({ code, message, detail: null });

/** A report without one setting's findings and row, as after a fix that took it out. */
function without(report: PortabilityReport, key: string): PortabilityReport {
  const next = clone(report);
  next.rows = next.rows.filter((r) => r.key !== key);
  for (const e of next.engines) {
    e.findings = e.findings.filter((f) => f.key !== key);
    const n = (v: string) => e.findings.filter((f) => f.verdict === v).length;
    e.counts = { blockers: n("blocker"), issues: n("issue"), unchecked: n("unchecked"), notes: n("note") };
    e.status = e.counts.blockers ? "blockers" : e.counts.issues ? "issues" : e.counts.unchecked ? "unchecked" : "ready";
  }
  return next;
}

/** The shop's report as its file reads now. */
function shopNow(): PortabilityReport {
  const base = is("blockers") && !initFixed ? BLOCKED : SHOP;
  return loopbackFixed ? without(base, "port-default") : clone(base);
}

function reportFor(file: string): PortabilityReport | null {
  if (file === SHOP_FILE) return shopNow();
  if (file === BLOG_FILE) return clone(BLOG);
  if (file === STOREFRONT_FILE) return { ...shopNow(), name: "storefront", file: STOREFRONT_FILE };
  return null;
}

/** A report for a file the demo doesn't know: nothing in it that engines treat differently. */
function plain(file: string): PortabilityReport {
  const name = file.split(/[\\/]/).at(-2) ?? "app";
  return {
    kind: "app",
    name,
    file,
    engines: SHOP.engines.map((e) => ({ engine: e.engine, here: e.here, status: "ready", counts: { blockers: 0, issues: 0, unchecked: 0, notes: 0 }, findings: [], ...(e.caveat ? { caveat: e.caveat } : {}) })),
    rows: [],
    checked: SHOP.checked,
    tookUs: 210,
  };
}

/** The Move plan's standalone container, as `migrate::plan` reports it for a move. */
export const dashboardPortability = (): PortabilityReport => clone(DASHBOARD);

const fileName = (file: string) => file.split(/[\\/]/).pop() ?? file;

export const handlers: Record<string, Handler> = {
  app_portability: (a) => {
    const file = String(a.file);
    if (is("error") && file === SHOP_FILE) return fail("io", `Quayside couldn't read ${file}: The process cannot access the file because it is being used by another process. (os error 32)`);
    return reportFor(file) ?? plain(file);
  },
  portability_fix_preview: (a) => {
    const ids = (a.fixes as string[]) ?? [];
    const file = String(a.file);
    if (file === SHOP_FILE && ids.includes("remove:worker:init") && is("blockers") && !initFixed) return clone(INIT_PREVIEW);
    if (file === SHOP_FILE && ids.some((i) => i.startsWith("loopback:")) && !loopbackFixed) {
      const preview: PortabilityFixPreview = clone(LOOPBACK_PREVIEW);
      preview.fixes = preview.fixes.filter((f) => ids.includes(f.id));
      return preview;
    }
    return { file, hash: "0000000000000000", fixes: ids.map((i) => ({ id: i, title: i, refused: "There's nothing to change." })), diff: [], blocked: "There's nothing to change." } satisfies PortabilityFixPreview;
  },
  portability_fix_apply: (a) => {
    const ids = (a.fixes as string[]) ?? [];
    const file = String(a.file);
    const name = fileName(file);
    let title: string;
    let undo: () => void;
    if (ids.includes("remove:worker:init") && !initFixed) {
      initFixed = true;
      title = `Removed init: true from worker in ${name}`;
      undo = () => (initFixed = false);
    } else if (ids.some((i) => i.startsWith("loopback:")) && !loopbackFixed) {
      loopbackFixed = true;
      const n = ids.filter((i) => i.startsWith("loopback:")).length;
      title = n === 1 ? `Published ${ids[0].slice("loopback:".length)}'s ports on 127.0.0.1 in ${name}` : `Made ${n} changes for other engines in ${name}`;
      undo = () => (loopbackFixed = false);
    } else {
      return fail("invalidInput", "The compose file changed since Quayside showed these changes. Look them over again.");
    }
    const token = `demo-undo-${++undoCount}`;
    undos.set(token, { title, undo });
    return { file, title, fixed: ids.length, undo: token };
  },
  portability_fix_undo: (a) => {
    const kept = undos.get(String(a.undo));
    if (!kept) return fail("invalidInput", "Quayside no longer has that change, so it can't undo it.");
    undos.delete(String(a.undo));
    kept.undo();
    return { file: SHOP_FILE, title: `Undid “${kept.title}”` };
  },
};
