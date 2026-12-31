// The Dockerfile workbench and publish readiness in the demo: one Dockerfile whose findings
// follow its text (so fixes visibly change it), base image advice for node:22, and readiness for
// the demo's images.
import type { BaseAdvice, DockerfileCheck, DockerfileFinding, FixPreview, Readiness, ReadinessItem } from "../../src/lib/craft";

export const DEMO_DOCKERFILE_PATH = "C:\\src\\storefront\\api\\Dockerfile";
const CONTEXT = "C:\\src\\storefront\\api";

let text = [
  "# syntax=docker/dockerfile:1",
  "FROM node:22",
  "WORKDIR app",
  "COPY . .",
  "RUN apt-get update && \\",
  "    apt-get install -y curl",
  "RUN npm install",
  "ENV API_TOKEN=changeme",
  "EXPOSE 3000",
  "CMD npm start",
  "",
].join("\n");
let ignoreExists = false;

const lineIn = (t: string, needle: string) => t.split("\n").findIndex((l) => l.includes(needle)) + 1;

function f(partial: Omit<DockerfileFinding, "id" | "endLine" | "dockerCheck" | "snippet" | "fixable"> & Partial<DockerfileFinding>): DockerfileFinding {
  return { id: `${partial.rule}:${partial.line}`, endLine: partial.line, dockerCheck: null, snippet: null, fixable: false, ...partial };
}

function findings(text: string, ignoreExists: boolean): DockerfileFinding[] {
  const out: DockerfileFinding[] = [];
  const has = (s: string) => text.includes(s);
  const lineOf = (needle: string) => lineIn(text, needle);
  const secret = lineOf("ENV API_TOKEN");
  if (secret)
    out.push(f({ rule: "secret-in-arg-or-env", category: "security", severity: "problem", line: secret, title: "API_TOKEN looks like a secret in ENV", detail: "ENV values are saved in the image's configuration, so anyone who can pull the image can read them with docker inspect.", fix: "Remove the value from the Dockerfile and pass it as a build secret, which is never saved in the image.", snippet: "RUN --mount=type=secret,id=api-token,env=API_TOKEN \\\n    <command that needs it>", dockerCheck: "SecretsUsedInArgOrEnv" }));
  const from = lineOf("FROM ");
  if (from && !has("USER "))
    out.push(f({ rule: "runs-as-root", category: "security", severity: "warning", line: from, title: "The image runs as root", detail: "The final stage never sets USER, so the container's process runs as root. Anyone who breaks into it starts with full control of the container, and of any host folders mounted into it.", fix: "Switch to the user the base image already has, before CMD or ENTRYPOINT.", snippet: "USER node", fixable: true }));
  const workdir = lineOf("WORKDIR app");
  if (workdir) out.push(f({ rule: "relative-workdir", category: "correctness", severity: "warning", line: workdir, title: "WORKDIR is a relative path", detail: "A relative WORKDIR is resolved against the base image's working folder, which you don't control and which can change between base image versions.", fix: "Use an absolute path.", snippet: "WORKDIR /app", dockerCheck: "WorkdirRelativePath", fixable: true }));
  const copy = lineOf("COPY . .");
  if (copy && lineOf("npm install") > copy)
    out.push(f({ rule: "copy-before-install", category: "cache", severity: "warning", line: copy, title: "Any code change reinstalls every npm dependency", detail: `This COPY brings in the whole folder before the npm install on line ${lineOf("npm install")}. Docker reruns every step after a COPY whose files changed, so editing one source file reinstalls every dependency.`, fix: "Copy only the dependency manifests, install, then copy the rest.", snippet: "COPY package.json package-lock.json ./\nRUN npm ci\nCOPY . ." }));
  if (copy && !ignoreExists)
    out.push(f({ rule: "no-dockerignore", category: "cache", severity: "warning", line: copy, title: "There's no .dockerignore", detail: "COPY . sends the whole folder to the engine as the build context. Without a .dockerignore that includes the repository's history, installed packages, local build output and .env files, which slows every build, busts the cache and can put secrets in the image.", fix: "Create a .dockerignore next to the Dockerfile.", snippet: ".git\nnode_modules\n.env*\n!.env.example\nDockerfile*\n.dockerignore", fixable: true }));
  const apt = lineOf("RUN apt-get update");
  if (apt) {
    const end = apt + 1;
    if (!has("--no-install-recommends"))
      out.push(f({ rule: "apt-install-recommends", category: "size", severity: "warning", line: apt, endLine: end, title: "apt-get installs recommended packages too", detail: "By default apt also installs every recommended package, often tens of megabytes your app never uses.", fix: "Add --no-install-recommends and list what you need.", fixable: true }));
    if (!has("/var/lib/apt/lists"))
      out.push(f({ rule: "apt-lists-left", category: "size", severity: "warning", line: apt, endLine: end, title: "apt's package lists stay in the image", detail: "apt-get update downloads package lists into /var/lib/apt/lists. Unless the same RUN removes them, they're stored in the layer for good.", fix: "Remove them at the end of the same RUN.", snippet: "&& rm -rf /var/lib/apt/lists/*", fixable: true }));
  }
  const npm = lineOf("RUN npm install");
  if (npm) {
    out.push(f({ rule: "cache-mount", category: "cache", severity: "note", line: npm, title: "npm downloads everything again on each rebuild", detail: "When this layer rebuilds, the package manager starts with an empty cache. A BuildKit cache mount keeps its downloads between builds without putting them in the image.", fix: "Add a cache mount for its download folder.", snippet: "RUN --mount=type=cache,target=/root/.npm \\\n    npm install" }));
    out.push(f({ rule: "dev-dependencies-in-final-image", category: "size", severity: "note", line: npm, title: "The final image installs dev dependencies", detail: "npm ci and npm install include devDependencies (test runners, bundlers, type definitions) unless told otherwise, and the final image ships them.", fix: "Install production dependencies only, or build in an earlier stage and copy the output.", snippet: "RUN npm ci --omit=dev" }));
  }
  const cmd = lineOf("CMD npm start");
  if (cmd) out.push(f({ rule: "shell-form-cmd", category: "correctness", severity: "warning", line: cmd, title: "CMD uses shell form", detail: "In shell form Docker runs the command through /bin/sh -c, so the shell is process 1, not your program. The shell doesn't pass on SIGTERM, so docker stop waits 10 seconds and then kills the container without letting your program shut down cleanly.", fix: "Use the JSON (exec) form.", snippet: 'CMD ["npm","start"]', dockerCheck: "JSONArgsRecommended", fixable: true }));
  if (from && !text.includes("@sha256:")) {
    // The image alone, as the Rust check names it: not a --platform flag before it or a stage name after it.
    const image = text.split("\n")[from - 1].slice(5).trim().split(/\s+/).find((word) => !word.startsWith("--")) ?? "";
    out.push(f({ rule: "base-not-pinned", category: "security", severity: "note", line: from, title: `${image} can change under the same tag`, detail: "Publishers rebuild tags for security fixes, so the same tag can give you a different image later. Pinning the digest makes builds repeatable; a tool such as Dependabot or Renovate keeps it current.", fix: "Pin the digest after the tag when you need repeatable builds." }));
  }
  const rank = { problem: 0, warning: 1, note: 2 };
  return out.sort((a, b) => rank[a.severity] - rank[b.severity] || a.line - b.line);
}

/** A check of the workbench's sample, or of the Dockerfile a demo build used (`other`). */
export function demoCheck(path = DEMO_DOCKERFILE_PATH, other: string | null = null): DockerfileCheck {
  const t = other ?? text;
  const lines = t.replace(/\n$/, "").split("\n");
  const instructions = lines
    .map((l, i) => ({ l, i }))
    .filter(({ l }) => /^[A-Z]+\s/.test(l))
    .map(({ l, i }) => {
      let end = i;
      while (lines[end]?.trimEnd().endsWith("\\")) end++;
      return { keyword: l.split(" ")[0], line: i + 1, endLine: end + 1, stage: 0 };
    });
  const froms = instructions.filter((i) => i.keyword === "FROM");
  const stages = froms.map((f, n) => {
    const [base, as, name] = lines[f.line - 1].slice(5).trim().split(/\s+/);
    const end = froms[n + 1]?.line ?? lines.length + 1;
    const copies = lines.slice(f.line, end - 1).flatMap((l) => /--from=(\S+)/.exec(l)?.[1] ?? []);
    return { index: n, name: as?.toUpperCase() === "AS" ? name : null, base, line: f.line, fromStage: null as number | null, copiesFrom: copies as unknown as number[], image: base as string | null, isFinal: n === froms.length - 1 };
  });
  for (const s of stages) {
    const at = stages.findIndex((o) => o.name === s.base);
    if (at >= 0 && at < s.index) (s.fromStage = at), (s.image = null);
    s.copiesFrom = (s.copiesFrom as unknown as string[]).map((c) => stages.findIndex((o) => o.name === c)).filter((i) => i >= 0 && i < s.index);
  }
  for (const i of instructions) i.stage = Math.max(0, froms.filter((f) => f.line <= i.line).length - 1);
  const context = path.replace(/\\[^\\]+$/, "");
  // An empty file is still a file of its own: "" isn't the sample.
  const own = other !== null;
  return {
    path,
    context: own ? context : CONTEXT,
    text: t,
    fingerprint: String(t.length) + String(ignoreExists),
    ignoreFile: `${own ? context : CONTEXT}\\.dockerignore`,
    ignoreExists: own ? true : ignoreExists,
    findings: findings(t, own ? true : ignoreExists),
    instructions,
    stages,
    info: { stages: stages.flatMap((s) => (s.name ? [s.name] : [])), args: [], from_count: stages.length },
    contextTruncated: false,
  };
}

function edit(id: string) {
  const [rule] = id.split(":");
  if (rule === "relative-workdir") text = text.replace("WORKDIR app", "WORKDIR /app");
  else if (rule === "apt-install-recommends") text = text.replace("apt-get install -y curl", "apt-get install -y --no-install-recommends curl");
  else if (rule === "apt-lists-left") text = text.replace(/(apt-get install -y[^\n]*curl)\n/, "$1 \\\n    && rm -rf /var/lib/apt/lists/*\n");
  else if (rule === "shell-form-cmd") text = text.replace("CMD npm start", 'CMD ["npm","start"]');
  else if (rule === "runs-as-root") text = text.replace(/\n(CMD [^\n]*)/, "\nUSER node\n$1");
  else if (rule === "no-dockerignore") ignoreExists = true;
  else if (rule === "base") text = text.replace(/^FROM \S+/m, `FROM ${id.split(":").slice(2).join(":")}`);
  else return false;
  return true;
}

/** A line diff (longest common subsequence) with three lines of context, as the app's Myers diff shows it. */
function diff(before: string, after: string) {
  const a = before ? before.replace(/\n$/, "").split("\n") : [];
  const b = after.replace(/\n$/, "").split("\n");
  const lcs = Array.from({ length: a.length + 1 }, () => new Array<number>(b.length + 1).fill(0));
  for (let i = a.length - 1; i >= 0; i--) for (let j = b.length - 1; j >= 0; j--) lcs[i][j] = a[i] === b[j] ? lcs[i + 1][j + 1] + 1 : Math.max(lcs[i + 1][j], lcs[i][j + 1]);
  type Line = { kind: "context" | "add" | "remove" | "gap"; old: number | null; new: number | null; text: string };
  const all: Line[] = [];
  let i = 0;
  let j = 0;
  while (i < a.length || j < b.length) {
    if (i < a.length && j < b.length && a[i] === b[j]) all.push({ kind: "context", old: ++i, new: ++j, text: a[i - 1] });
    else if (j < b.length && (i >= a.length || lcs[i][j + 1] >= lcs[i + 1][j])) all.push({ kind: "add", old: null, new: ++j, text: b[j - 1] });
    else all.push({ kind: "remove", old: ++i, new: null, text: a[i - 1] });
  }
  const near = all.map((_, k) => all.slice(Math.max(0, k - 3), k + 4).some((l) => l.kind !== "context"));
  const out: Line[] = [];
  all.forEach((l, k) => {
    if (near[k]) out.push(l);
    else if (out.length && out[out.length - 1].kind !== "gap" && near.slice(k + 1).some(Boolean)) out.push({ kind: "gap", old: null, new: null, text: "" });
  });
  return out;
}

function planned(fixes: string[]) {
  const saved = { text, ignoreExists };
  const applied: string[] = [];
  const skipped: string[] = [];
  for (const id of fixes) (edit(id) ? applied : skipped).push(id);
  const result = { text, ignoreExists, applied, skipped };
  ({ text, ignoreExists } = saved);
  return result;
}

export function demoFixPreview(fixes: string[]): FixPreview {
  const next = planned(fixes);
  const files: FixPreview["files"] = [];
  if (next.text !== text) files.push({ path: DEMO_DOCKERFILE_PATH, created: false, diff: diff(text, next.text) });
  if (next.ignoreExists && !ignoreExists) files.push({ path: `${CONTEXT}\\.dockerignore`, created: true, diff: diff("", ".git\nnode_modules\n.env*\n!.env.example\nDockerfile*\n.dockerignore") });
  return { files, applied: next.applied, skipped: next.skipped.map((s) => `${s}: no longer applies`) };
}

export function demoFixApply(fixes: string[]): DockerfileCheck {
  const next = planned(fixes);
  text = next.text;
  ignoreExists = next.ignoreExists;
  return demoCheck();
}

export function demoBaseAdvice(image: string): BaseAdvice {
  const MB = 1_000_000;
  if (!image.startsWith("node:")) return { image, size: 48 * MB, platform: "linux/amd64", candidates: [], note: null };
  const v = image.slice(5).split("-")[0];
  return {
    image,
    size: 392 * MB,
    platform: "linux/amd64",
    note: null,
    candidates: [
      { reference: `node:${v}-slim`, variant: "slim", swap: true, size: 79 * MB, tradeoffs: ["Leaves out many system packages; install any your app needs with the package manager."] },
      { reference: `node:${v}-alpine`, variant: "alpine", swap: true, size: 57 * MB, tradeoffs: ["Alpine uses musl libc, so native modules and some binaries built for glibc need rebuilding or behave differently."] },
      {
        reference: `gcr.io/distroless/nodejs${v.split(".")[0]}-debian12`,
        variant: "distroless",
        swap: false,
        size: 46 * MB,
        tradeoffs: ["No shell or package manager, so you can't docker exec into it or install anything at build time in that stage.", "Needs a multi-stage build: build in the current image, then copy the output into this one."],
      },
    ],
  };
}

const item = (id: string, status: ReadinessItem["status"], title: string, detail: string, more: Partial<ReadinessItem> = {}): ReadinessItem => ({ id, status, title, detail, fix: null, snippet: null, evidence: [], action: null, ...more });

export function demoReadiness(image: string, imageId: string, layersRead: boolean, scanned: { critical: number; high: number } | null): Readiness {
  const shop = image.startsWith("shop-api");
  const groups: Readiness["groups"] = [
    {
      id: "runtime",
      title: "Runtime",
      items: [
        shop
          ? item("user", "pass", "Runs as node", "The process doesn't run as root.")
          : item("user", "fail", "Runs as root", "The image doesn't set a user, so its process runs as root. Anyone who breaks into the container starts with full control of it, and of host folders mounted into it.", { fix: "Create a user with a fixed UID in the Dockerfile and switch to it before CMD.", snippet: "RUN useradd --create-home --uid 10001 app\nUSER app" }),
        shop
          ? item("healthcheck", "pass", "Has a health check", "Docker and compose can tell when the app is ready or stuck.", { evidence: ["wget -qO- http://localhost:3000/health"] })
          : item("healthcheck", "warn", "No health check", "Without one, Docker reports the container as running even when the app inside has hung. Compose can't wait for it to be ready. Kubernetes ignores it and uses probes, so skip this if that's where it runs.", { fix: "Add a HEALTHCHECK that asks the app itself, using a tool the image has." }),
        item("signals", "pass", "Your program is process 1", "It gets SIGTERM directly when the container stops."),
      ],
    },
    {
      id: "secrets",
      title: "Secrets",
      items: [
        shop
          ? item("env", "fail", "Its environment holds secrets", "ENV values are part of the image. Anyone who can pull it reads them with docker inspect.", { fix: "Remove them from the Dockerfile and pass them when the container starts, or as build secrets.", evidence: ["API_TOKEN"], action: { kind: "openTab", tab: "config" } })
          : item("env", "pass", "No secrets in its environment", "None of its environment variables look like passwords, tokens or keys."),
        item("history", "pass", "No secrets in its build history", "Its build steps don't show passwords, tokens or keys."),
        layersRead
          ? item("files", "pass", "No credential files", "No .env files, private keys or credential files in its filesystem.")
          : item("files", "unknown", "Credential files not checked", "Quayside reads the image's layers to check its files. That takes a moment for a large image.", { action: { kind: "readLayers" } }),
      ],
    },
    {
      id: "contents",
      title: "Contents",
      items: layersRead
        ? [
            item("efficiency", "pass", "Efficiency 100%", "0.1 MB is stored more than once or deleted in a later layer."),
            item("writable", "pass", "No files writable by everyone", "Only their owners can change the image's files."),
            item("tools", "info", "It includes a shell and a package manager (apk)", "Handy for debugging. Someone who breaks in can use them too. Distroless and chiseled images leave them out."),
          ]
        : [item("contents", "unknown", "Contents not checked", "Quayside reads the image's layers to check its files. That takes a moment for a large image.", { action: { kind: "readLayers" } })],
    },
    {
      id: "supply",
      title: "Supply chain",
      items: [
        !scanned
          ? item("vulnerabilities", "unknown", "Not scanned for vulnerabilities", "Scan it with Trivy or Grype to find known vulnerabilities in its packages.", { action: { kind: "scan" } })
          : scanned.critical
            ? item("vulnerabilities", "fail", `${scanned.critical} critical vulnerabilities`, `The last scan found ${scanned.critical} critical and ${scanned.high} high.`, { fix: "Rebuild on a newer base image tag, and update the packages that have fixes.", action: { kind: "openTab", tab: "security" } })
            : scanned.high
              ? item("vulnerabilities", "warn", `${scanned.high} high vulnerabilities`, `The last scan found ${scanned.high} high.`, { fix: "Rebuild on a newer base image tag, and update the packages that have fixes.", action: { kind: "openTab", tab: "security" } })
              : item("vulnerabilities", "pass", "No critical or high vulnerabilities", "The last scan found 2 medium and 5 low.", { action: { kind: "openTab", tab: "security" } }),
        shop ? item("sbom", "pass", "Its packages are listed", "Quayside has its SBOM, which you can attach when you publish.", { action: { kind: "openTab", tab: "packages" } }) : item("sbom", "unknown", "No SBOM yet", "An SBOM lists every package in the image, so people who pull it can check what's inside.", { action: { kind: "listPackages" } }),
        item("labels", "warn", "Missing standard labels", "Registries, scanners and Dependabot read the OCI labels to link an image to its source, version and license.", {
          fix: "Add the missing labels to the final stage.",
          evidence: ["org.opencontainers.image.revision", "org.opencontainers.image.licenses"],
          snippet: 'LABEL org.opencontainers.image.revision="<git commit>" \\\n      org.opencontainers.image.licenses="MIT"',
        }),
        image.endsWith(":latest") || !image.includes(":")
          ? item("tag", "warn", "Tagged latest", "latest moves with every push, so people can't pin a version or roll back to one.", { fix: "Tag it with a version, such as 1.4.0, before you push. You can push latest as well." })
          : item("tag", "pass", `Tagged ${image.split(":").pop()}`, "A version tag lets people pin what they pull."),
      ],
    },
    {
      id: "platform",
      title: "Platform",
      items: [item("platform", "info", "Built for linux/amd64", "To publish for Arm machines (Apple silicon, Graviton, Raspberry Pi) as well, build for both platforms with buildx.", { snippet: "docker buildx build --platform linux/amd64,linux/arm64 -t <name>:<version> --push ." })],
    },
  ];
  const all = groups.flatMap((g) => g.items);
  const failures = all.filter((i) => i.status === "fail").length;
  return { image, imageId, ready: failures === 0, failures, warnings: all.filter((i) => i.status === "warn").length, unknown: all.filter((i) => i.status === "unknown").length, groups, layersRead, base: shop ? "node:22-alpine" : null };
}
