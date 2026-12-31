/**
 * Validate, optimize and secure in the Dockerfile editor (docs/specs/dockerfile-editor.md,
 * "Validate, optimize, secure"): BuildKit's checks, base images' end of life, and Quayside's new
 * security checks, laid over the editor's checks of the text (dockerfile-editor.ts). A legacy
 * Dockerfile trips each new check; the shop's api/Dockerfile has builds in the history, so its lines
 * carry their step times. Scans remember what they scanned, so a scan's report shows afterwards.
 */
import { lineDiff } from "../../../src/components/dockerfileEditor/diff";
import type { EngineErrorPayload, EngineKind, ScanReport, Vulnerability } from "../../../src/lib/api";
import type { DockerfileCheck, DockerfileFinding } from "../../../src/lib/craft";
import type { TextFix } from "../../../src/lib/dockerfileEditor";
import type { BaseLifecycle, Lifecycle, Validation } from "../../../src/lib/dockerfileInsights";
import { demoDockerfiles } from "../dockerfileStore";
import type { Handler } from "../plumbing";
import { job, timeline } from "../plumbing";
import { NOW } from "../util";
import { engines, scenario } from "../world";

export const scenarios = {
  "dockerfile-insights-no-scanner": "Neither Trivy nor Grype is installed: the Security panel offers to get Trivy.",
  "dockerfile-insights-old-buildx": "Docker Engine's Buildx is older than 0.15, so it can't run BuildKit's checks.",
  "dockerfile-insights-scanned": "The legacy Dockerfile's base image, node:16-bullseye-slim, was scanned this morning.",
};

const is = (name: string) => scenario === `dockerfile-insights-${name}`;

export const LEGACY_PATH = "C:\\src\\legacy\\api\\Dockerfile";
export const BROKEN_PATH = "C:\\src\\legacy\\worker\\Dockerfile";
// A GitHub token's shape, put together here so the repository holds no token-shaped string.
const TOKEN = `ghp_${"Rk7Qe2Wm9Xa4Lc8Vb3Nd6Hs1Jt5Yp0Gz2Uf8"}`;
const LEGACY = [
  "# syntax=docker/dockerfile:1",
  "FROM node:16-bullseye AS build",
  "WORKDIR /src",
  "COPY package.json package-lock.json .npmrc ./",
  "RUN npm ci",
  "COPY . .",
  "RUN --network=host npm run build",
  "",
  "FROM node:16-bullseye-slim",
  "WORKDIR /app",
  "RUN curl -k -fsSL https://downloads.example.com/agent/install.sh -o /tmp/install.sh && sh /tmp/install.sh",
  `ENV REPORTS_TOKEN=${TOKEN}`,
  "COPY --from=build /src/dist ./dist",
  "COPY .env ./",
  "USER node",
  "EXPOSE 3000",
  'CMD ["node", "dist/server.js"]',
  "",
].join("\n");
demoDockerfiles.set(LEGACY_PATH, LEGACY);
demoDockerfiles.set(BROKEN_PATH, "FROM python:3.13-slim\nWORKDIR /srv\nCOPY . .\nRUNN pip install -r requirements.txt\nCMD [\"python\", \"-m\", \"worker\"]\n");

// ───────────── Engines ─────────────

const CHECK_REASONS: Partial<Record<EngineKind, string>> = {
  wslc: "The Buildx in WSL Containers' session has no --call option, which BuildKit's checks need. Quayside's own checks still run as you type.",
  podman: "Podman builds with Buildah, which has no BuildKit checks. Quayside's own checks still run as you type.",
  apple: "Apple's builder has no BuildKit checks. Quayside's own checks still run as you type.",
  windows: "Docker's Windows engine builds with its classic builder, which has no BuildKit: no build secrets, other platforms, cache options, builders, Bake or build history.",
};
for (const e of engines) {
  const reason = CHECK_REASONS[e.kind];
  e.capabilities.push(reason ? { feature: "builds.check", support: "unsupported", reason } : { feature: "builds.check", support: "available" });
}

// ───────────── End of life, as craft/eol.rs's table has it on 2026-12-31 ─────────────

const TAKEN = "2026-12-31";
const SOURCE = `Dates from endoflife.date, as of ${TAKEN}.`;
const NODE: Record<string, string> = { "14": "2023-04-30", "16": "2023-09-11", "18": "2025-04-30", "20": "2026-04-30", "22": "2027-04-30", "24": "2028-04-30", "26": "2029-04-30" };
const DEBIAN: Record<string, { version: string; until: string; regular: string }> = {
  buster: { version: "10", until: "2024-06-30", regular: "2022-09-10" },
  bullseye: { version: "11", until: "2026-08-31", regular: "2024-08-14" },
  bookworm: { version: "12", until: "2028-06-30", regular: "2026-07-11" },
  trixie: { version: "13", until: "2030-06-30", regular: "2028-08-09" },
};
const ended = (until: string) => until < TAKEN;

interface Eol {
  release: string;
  stage: "ended" | "lts";
  /** The day support ended, or regular support did for a release in LTS. */
  on: string;
  until: string;
  underneath: boolean;
  also: string | null;
  newest: string;
  replacement: string;
}

/** `node:16-bullseye-slim` as its Node.js and Debian parts. */
function partsOf(image: string) {
  const m = /^(?:docker\.io\/(?:library\/)?)?node:([^@]+)/.exec(image);
  if (!m) return null;
  const words = m[1].split("-");
  const node = /^\d+$/.test(words[0]) ? words[0] : null;
  const debian = words.find((w) => w in DEBIAN) ?? null;
  return { words, node, debian };
}

function eolOf(image: string): Eol | null {
  const parts = partsOf(image);
  if (!parts) return null;
  const { words, node, debian } = parts;
  const os = debian ? DEBIAN[debian] : null;
  const osName = debian && os ? `Debian ${os.version} (${debian})` : null;
  const kept = words.slice(1).filter((w) => w !== debian);
  if (node && NODE[node] && ended(NODE[node])) {
    return {
      release: `Node.js ${node}`,
      stage: "ended",
      on: NODE[node],
      until: NODE[node],
      underneath: false,
      also: os && osName && ended(os.until) ? `The ${osName} under it reached its end of life on ${os.until} too.` : null,
      newest: "Node.js 26",
      replacement: `node:${["26", ...kept].join("-")}`,
    };
  }
  if (!os || !osName) return null;
  const replacement = `node:${[words[0], ...kept].join("-")}`;
  if (ended(os.until)) return { release: osName, stage: "ended", on: os.until, until: os.until, underneath: true, also: null, newest: "Debian 13 (trixie)", replacement };
  if (ended(os.regular)) return { release: osName, stage: "lts", on: os.regular, until: os.until, underneath: true, also: null, newest: "Debian 13 (trixie)", replacement };
  return null;
}

function lifecycle(image: string): Lifecycle[] {
  const parts = partsOf(image);
  if (!parts) return [];
  const out: Lifecycle[] = [];
  if (parts.node && NODE[parts.node]) out.push({ release: `Node.js ${parts.node}`, until: NODE[parts.node], ended: ended(NODE[parts.node]), regularUntil: null, underneath: false });
  if (parts.debian) {
    const os = DEBIAN[parts.debian];
    out.push({ release: `Debian ${os.version} (${parts.debian})`, until: os.until, ended: ended(os.until), regularUntil: os.regular, underneath: true });
  }
  return out;
}

// ───────────── The new checks, on the demo's text ─────────────

const finding = (rule: string, line: number, f: Omit<DockerfileFinding, "id" | "rule" | "line" | "endLine" | "category" | "dockerCheck">): DockerfileFinding => ({
  id: `${rule}:${line}`,
  rule,
  line,
  endLine: line,
  category: "security",
  dockerCheck: null,
  ...f,
});

const fromImage = (line: string) => /^FROM\s+(?:--\S+\s+)*(\S+)/i.exec(line)?.[1] ?? null;

/** What base-end-of-life, secret-in-source, insecure-download, insecure-build and key-in-image find in `text`. */
function newFindings(text: string): DockerfileFinding[] {
  const out: DockerfileFinding[] = [];
  text.split("\n").forEach((raw, i) => {
    const n = i + 1;
    const line = raw.replace(/\r$/, "");
    const image = fromImage(line);
    const eol = image ? eolOf(image) : null;
    if (image && eol) {
      const title =
        eol.stage === "lts"
          ? `${image} is built on ${eol.release}, in long-term support only`
          : eol.underneath
            ? `${image} is built on ${eol.release}, past its end of life`
            : `${eol.release} is past its end of life`;
      const detail =
        eol.stage === "lts"
          ? `Regular security support for ${eol.release} ended on ${eol.on}. Debian LTS keeps fixing it until ${eol.until}. ${eol.newest} is the current release. ${SOURCE}`
          : eol.underneath
            ? `${eol.release} reached its end of life on ${eol.on}, so the system packages in ${image} get no more security fixes. ${SOURCE}`
            : `${eol.release} reached its end of life on ${eol.on}, so security problems found since then stay in every image built on it.${eol.also ? ` ${eol.also}` : ""} ${SOURCE}`;
      out.push(
        finding("base-end-of-life", n, {
          severity: eol.stage === "lts" ? "note" : "warning",
          title,
          detail,
          fix: eol.underneath ? `Use ${eol.replacement}, which is built on a supported release.` : `Move to ${eol.replacement}: ${eol.newest}, with the same variant.`,
          snippet: line.trim().replace(image, eol.replacement),
          fixable: true,
        }),
      );
    }
    const token = /\bghp_[A-Za-z0-9]{36}\b/.exec(line);
    if (token)
      out.push(
        finding("secret-in-source", n, {
          severity: "problem",
          title: "A GitHub token is written in the Dockerfile",
          detail: `Line ${n} holds ghp_****. Anyone who can read the Dockerfile or its repository can use it, and the image's history keeps it too.`,
          fix: "Revoke it with whoever issued it, since it has already been shared, then pass a new one to the build as a secret, which is never saved in the image.",
          snippet: "RUN --mount=type=secret,id=token,env=TOKEN \\\n    <command that needs it>\n\n# docker build --secret id=token,env=TOKEN .",
          fixable: false,
        }),
      );
    if (/^RUN\b/i.test(line) && /\bcurl\b/.test(line) && /\s(-k|--insecure)\s/.test(line))
      out.push(
        finding("insecure-download", n, {
          severity: "warning",
          title: "curl skips the certificate check",
          detail: "With -k (--insecure), curl accepts any certificate, so anyone between the builder and the server can send a different file, and the build uses it.",
          fix: "Remove -k. If the server's certificate comes from your own certificate authority, add that authority to the image instead.",
          snippet: "COPY company-ca.crt /usr/local/share/ca-certificates/\nRUN update-ca-certificates",
          fixable: true,
        }),
      );
    if (/^RUN\s+--security=insecure\b/i.test(line))
      out.push(
        finding("insecure-build", n, {
          severity: "warning",
          title: "This RUN runs with every privilege",
          detail:
            "--security=insecure gives the step every Linux capability and the builder's devices, as a privileged container has. A package or script it runs can take over the builder, and the build only works with --allow security.insecure on a builder that permits it.",
          fix: "Remove --security=insecure. If a step really needs it, build that part on its own, on a builder you keep for it.",
          snippet: null,
          fixable: false,
        }),
      );
    else if (/^RUN\s+--network=host\b/i.test(line))
      out.push(
        finding("insecure-build", n, {
          severity: "note",
          title: "This RUN uses the host's network",
          detail:
            "--network=host lets the step reach whatever the builder's host can, services on its localhost included, so what it downloads or sends depends on the machine that builds it. Builds need --allow network.host for it.",
          fix: "Use the default network unless the step needs something only the host can reach.",
          snippet: null,
          fixable: false,
        }),
      );
    const copy = /^(COPY|ADD)\s+(?:--\S+\s+)*(.+)$/i.exec(line);
    if (copy) {
      const sources = copy[2].trim().split(/\s+/).slice(0, -1);
      const key = sources.find((s) => /(^|\/)(\.npmrc|\.pypirc|\.env(\.(?!example|sample|template)[a-z]+)?|id_rsa|id_ed25519)$/.test(s));
      if (key) {
        const name = key.split("/").pop() ?? key;
        const env = name.startsWith(".env");
        out.push(
          finding("key-in-image", n, {
            severity: "problem",
            title: `${copy[1].toUpperCase()} puts ${name} in the image`,
            detail: `Every file ${copy[1].toUpperCase()} adds stays in its layer, even when a later step deletes it, so anyone who can pull the image can read ${env ? "the settings in it" : name === ".npmrc" ? "the registry tokens in it" : "the key"}.`,
            fix: env
              ? "Pass settings to the container when it starts instead, and leave the file out with .dockerignore."
              : "Mount it only for the install with RUN --mount=type=secret, and leave it out with .dockerignore.",
            snippet: env ? "# docker run --env-file .env <image>" : "RUN --mount=type=secret,id=npmrc,target=/root/.npmrc npm ci\n\n# docker build --secret id=npmrc,src=$HOME/.npmrc .",
            fixable: false,
          }),
        );
      }
    }
  });
  return out;
}

const RANK = { problem: 0, warning: 1, note: 2 } as const;

function withNewFindings(check: DockerfileCheck): DockerfileCheck {
  const added = newFindings(check.text).filter((f) => !check.findings.some((g) => g.id === f.id));
  if (added.length === 0) return check;
  return { ...check, findings: [...check.findings, ...added].sort((a, b) => RANK[a.severity] - RANK[b.severity] || a.line - b.line) };
}

/** Makes this file's fixes, and `base:` swaps on the line they name; anything else is left to the editor's fixture. */
function ownFix(text: string, id: string): string | null {
  const [rule, at] = id.split(":");
  const n = Number(at);
  const lines = text.split("\n");
  const line = lines[n - 1];
  if (line === undefined) return null;
  let next: string | null = null;
  if (rule === "base-end-of-life") {
    const image = fromImage(line);
    const eol = image ? eolOf(image) : null;
    if (image && eol) next = line.replace(image, eol.replacement);
  } else if (rule === "insecure-download") {
    next = line.replace(/ (-k|--insecure)(?= )/, "");
  } else if (rule === "base") {
    const image = fromImage(line);
    const to = id.split(":").slice(2).join(":");
    if (image) next = line.replace(image, to);
  }
  if (next === null || next === line) return null;
  lines[n - 1] = next;
  return lines.join("\n");
}

// ───────────── BuildKit's checks ─────────────

const RULES: Record<string, { description: string; url: string }> = {
  StageNameCasing: { description: "Stage names should be lowercase", url: "https://docs.docker.com/go/dockerfile/rule/stage-name-casing/" },
  FromAsCasing: { description: "The 'as' keyword should match the case of the 'from' keyword", url: "https://docs.docker.com/go/dockerfile/rule/from-as-casing/" },
  MaintainerDeprecated: { description: "The MAINTAINER instruction is deprecated, use a label instead to define an image author", url: "https://docs.docker.com/go/dockerfile/rule/maintainer-deprecated/" },
  WorkdirRelativePath: {
    description: "Relative workdir without an absolute workdir declared within the build can have unexpected results if the base image changes",
    url: "https://docs.docker.com/go/dockerfile/rule/workdir-relative-path/",
  },
  SecretsUsedInArgOrEnv: { description: "Sensitive data should not be used in the ARG or ENV commands", url: "https://docs.docker.com/go/dockerfile/rule/secrets-used-in-arg-or-env/" },
  JSONArgsRecommended: { description: "JSON arguments recommended for ENTRYPOINT/CMD to prevent unintended behavior related to OS signals", url: "https://docs.docker.com/go/dockerfile/rule/json-args-recommended/" },
};
const KEYWORDS = new Set(["FROM", "RUN", "CMD", "LABEL", "MAINTAINER", "EXPOSE", "ENV", "ADD", "COPY", "ENTRYPOINT", "VOLUME", "USER", "WORKDIR", "ARG", "ONBUILD", "STOPSIGNAL", "HEALTHCHECK", "SHELL"]);

/** What `docker buildx build --call=check` says about the demo's Dockerfiles (src-tauri/tests/fixtures/buildkit-check). */
function buildkitChecks(text: string): Validation {
  const warnings: Validation["warnings"] = [];
  const warn = (rule: string, line: number, detail: string) => warnings.push({ rule, ...RULES[rule], detail, line, endLine: line });
  const lines = text.replace(/\r/g, "").split("\n");
  let continued = false;
  for (let i = 0; i < lines.length; i++) {
    const n = i + 1;
    const line = lines[i];
    const was = continued;
    continued = line.trimEnd().endsWith("\\");
    if (was || !line.trim() || line.trimStart().startsWith("#")) continue;
    const [written = "", ...rest] = line.trim().split(/\s+/);
    const keyword = written.toUpperCase();
    if (!KEYWORDS.has(keyword)) return { warnings: [], error: { message: `dockerfile parse error on line ${n}: unknown instruction: ${written}`, line: n, endLine: n }, tookMs: 640 };
    if (keyword === "FROM" && rest[1]?.toUpperCase() === "AS") {
      if (rest[1] !== (written === "FROM" ? "AS" : "as")) warn("FromAsCasing", n, `'${rest[1]}' and '${written}' keywords' casing do not match`);
      if (rest[2] && rest[2] !== rest[2].toLowerCase()) warn("StageNameCasing", n, `Stage name '${rest[2]}' should be lowercase`);
    }
    if (keyword === "MAINTAINER") warn("MaintainerDeprecated", n, "Maintainer instruction is deprecated in favor of using label");
    if (keyword === "WORKDIR" && rest[0] && !rest[0].startsWith("/") && !rest[0].startsWith("$")) warn("WorkdirRelativePath", n, `Relative workdir "${rest[0]}" can have unexpected results if the base image changes`);
    if ((keyword === "ENV" || keyword === "ARG") && /(TOKEN|PASSWORD|SECRET|_KEY)\b/i.test(rest[0] ?? "")) warn("SecretsUsedInArgOrEnv", n, `Do not use ARG or ENV instructions for sensitive data (${keyword} "${(rest[0] ?? "").split("=")[0]}")`);
    if ((keyword === "CMD" || keyword === "ENTRYPOINT") && !rest.join(" ").startsWith("[")) warn("JSONArgsRecommended", n, `JSON arguments recommended for ${keyword} to prevent unintended behavior related to OS signals`);
  }
  warnings.sort((a, b) => (a.line ?? 0) - (b.line ?? 0) || a.rule.localeCompare(b.rule));
  return { warnings, error: null, tookMs: 1040 };
}

// ───────────── Scans of base images ─────────────

/** The legacy Dockerfile's bases, before and after its end-of-life fix, which scan to this file's reports. */
const LEGACY_BASE = /^node:(16|26)(-[a-z0-9.-]+)?(@sha256:[0-9a-f]+)?$/;
const scanned = new Set<string>(is("scanned") ? ["node:16-bullseye-slim"] : []);
const vuln = (id: string, severity: Vulnerability["severity"], pkg: string, installed: string, fixed: string | null, title: string): Vulnerability => ({ id, severity, package: pkg, installed, fixed, title, url: null });

function baseReport(engine: EngineKind, image: string): ScanReport {
  const old = image.startsWith("node:16");
  const vulnerabilities = old
    ? [
        vuln("CVE-2023-44487", "critical", "nodejs", "16.20.2", null, "HTTP/2 rapid reset can cause excessive work in a server"),
        vuln("CVE-2024-27983", "critical", "nodejs", "16.20.2", null, "Assertion failure in Node.js' HTTP/2 server"),
        vuln("CVE-2024-6119", "high", "libssl1.1", "1.1.1w-0+deb11u1", null, "openssl: possible denial of service in X.509 name checks"),
        vuln("CVE-2025-4802", "high", "libc6", "2.31-13+deb11u10", null, "glibc: static setuid binary dlopen may incorrectly search LD_LIBRARY_PATH"),
        vuln("CVE-2023-45853", "high", "zlib1g", "1:1.2.11.dfsg-2+deb11u2", null, "zlib: integer overflow in zipOpenNewFileInZip4_6"),
        vuln("CVE-2024-28182", "medium", "libnghttp2-14", "1.43.0-1+deb11u1", null, "nghttp2: CONTINUATION frames can use up memory"),
        vuln("CVE-2023-29491", "medium", "ncurses-base", "6.2+20201114-2+deb11u2", null, "ncurses: local users can corrupt memory with crafted terminfo files"),
        vuln("CVE-2022-27943", "low", "gcc-10-base", "10.2.1-6", null, "binutils: stack exhaustion in demangle_const"),
      ]
    : [vuln("CVE-2025-9230", "medium", "libcrypto3", "3.5.1-r0", "3.5.4-r0", "openssl: Out-of-bounds read & write in RFC 3211 KEK Unwrap")];
  const count = (s: Vulnerability["severity"]) => vulnerabilities.filter((v) => v.severity === s).length;
  return {
    image,
    imageId: null,
    engine,
    scanner: "trivy",
    scannerVersion: "0.67.2",
    scannedMs: NOW - 5 * 3_600_000,
    summary: { critical: count("critical"), high: count("high"), medium: count("medium"), low: count("low"), unknown: 0, fixable: vulnerabilities.filter((v) => v.fixed).length },
    vulnerabilities,
    scanners: [{ kind: "trivy", version: "0.67.2", found: vulnerabilities.length }],
  };
}

// ───────────── Commands ─────────────

const OLD_BUILDX: EngineErrorPayload = {
  code: "unsupported",
  message: "This Docker's Buildx can't run BuildKit's checks: they need Buildx 0.15 or later. Update Docker to run them. Quayside's own checks still run as you type.",
  detail: null,
};

export const handlers: Record<string, Handler> = {
  craft_dockerfile_validate: (a) => {
    if (is("old-buildx")) {
      return job<Validation>(a.jobId, (_, reject) => {
        const timer = window.setTimeout(() => reject(OLD_BUILDX), 400);
        return () => window.clearTimeout(timer);
      });
    }
    const result = buildkitChecks(String(a.text ?? ""));
    return timeline(a.jobId, 250, [() => undefined, () => undefined, () => undefined], () => result);
  },
  craft_base_lifecycle: (a): BaseLifecycle => ({ image: String(a.image), parts: lifecycle(String(a.image)), taken: TAKEN }),
};

export const wraps: Record<string, (base: Handler) => Handler> = {
  craft_dockerfile_check: (base) => (a) => withNewFindings(base(a) as DockerfileCheck),
  craft_dockerfile_check_text: (base) => (a) => {
    // A scenario can answer later (the editor's slow check), so take a promise as well as a check.
    const check = base(a) as DockerfileCheck | Promise<DockerfileCheck>;
    return check instanceof Promise ? check.then(withNewFindings) : withNewFindings(check);
  },
  craft_dockerfile_fix_text: (base) => (a) => {
    const original = String(a.text ?? "");
    let text = original;
    const mine: string[] = [];
    const theirs: string[] = [];
    for (const id of (a.fixes as string[]) ?? []) {
      const next = /^(base-end-of-life|insecure-download|base):/.test(id) ? ownFix(text, id) : null;
      if (next === null) theirs.push(id);
      else {
        text = next;
        mine.push(id);
      }
    }
    if (mine.length === 0) return base(a);
    const rest = theirs.length ? (base({ ...a, text, fixes: theirs }) as TextFix) : null;
    const final = rest?.text ?? text;
    const path = String(a.path ?? "");
    const files: TextFix["files"] = [{ path, created: false, diff: lineDiff(original, final) }, ...(rest?.files.filter((f) => f.path !== path) ?? [])];
    return { text: final, files, applied: [...mine, ...(rest?.applied ?? [])], skipped: rest?.skipped ?? [], wroteIgnore: rest?.wroteIgnore ?? false } satisfies TextFix;
  },
  security_scanners: (base) => (a) => (is("no-scanner") ? [] : base(a)),
  security_scan: (base) => (a) => {
    const image = String(a.image);
    const run = base(a) as Promise<ScanReport>;
    if (!LEGACY_BASE.test(image)) return run;
    return run.then(() => {
      scanned.add(image);
      return baseReport(a.engine as EngineKind, image);
    });
  },
  security_report: (base) => (a) => (scanned.has(String(a.image)) ? baseReport(a.engine as EngineKind, String(a.image)) : base(a)),
};
