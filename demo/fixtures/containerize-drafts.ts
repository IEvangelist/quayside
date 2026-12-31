/**
 * Containerize a Folder's drafts for the demo (demo/fixtures/features/w1-containerize.ts): what
 * Quayside's generator drafts for samples/containerize/express (as catalog) and
 * samples/containerize/go (as api) and samples/containerize/dotnet-solution (as shop, with its
 * API and its worker chosen), with the folder written as {{FOLDER}} and its name as {{NAME}},
 * so the page, its flows and the docs' screenshots show its real output.
 */
import type { Proposal, ProposedFile, Refinement } from "../../src/lib/containerize";

export const CATALOG: Proposal = {
  folder: "{{FOLDER}}",
  name: "{{NAME}}",
  report: {
    stack: "node",
    label: "Node.js",
    framework: "Express",
    version: { value: "26", from: null },
    tool: { value: "Yarn 1", from: "yarn.lock" },
    entry: { value: "node ./bin/www", from: "package.json" },
    port: { value: "3000", from: "bin/www" },
    evidence: [
      { file: "package.json", says: "lists express" },
      { file: "yarn.lock", says: "Yarn 1's lockfile" },
      { file: "package.json", says: "start runs node ./bin/www" },
      { file: "bin/www", says: "listens on port 3000" },
    ],
    notes: [],
    apps: [],
  },
  subprojects: [],
  bases: [
    { id: "slim", label: "Debian slim", image: "node:26-slim", detail: "Debian with glibc and few packages: works with most native modules." },
    { id: "alpine", label: "Alpine", image: "node:26-alpine", detail: "Smaller, with musl libc; native modules built for glibc won't load." },
  ],
  base: "slim",
  project: null,
  port: 3000,
  service: "web",
  files: [
    {
      name: "Dockerfile",
      path: "{{FOLDER}}\\Dockerfile",
      text: "# Quayside wrote this Dockerfile for an Express app on Node.js 26. Change anything you like.\n\n# Production dependencies install in their own stage, so editing code doesn't reinstall them.\nFROM node:26-slim AS deps\nWORKDIR /app\nRUN --mount=type=cache,target=/root/.npm \\\n    npm install --global --force corepack && corepack enable\nCOPY package.json yarn.lock ./\nRUN --mount=type=cache,target=/usr/local/share/.cache/yarn \\\n    yarn install --frozen-lockfile --production\n\nFROM node:26-slim\nWORKDIR /app\nENV NODE_ENV=production\nCOPY --from=deps /app/node_modules ./node_modules\nCOPY . .\nUSER node\nEXPOSE 3000\nHEALTHCHECK --interval=30s --timeout=5s --start-period=15s --retries=3 \\\n    CMD [\"node\", \"-e\", \"require('net').connect(3000, '127.0.0.1').on('connect', () => process.exit(0)).on('error', () => process.exit(1))\"]\nCMD [\"node\", \"./bin/www\"]\n",
      state: "new",
      current: null,
      diff: [],
    },
    {
      name: ".dockerignore",
      path: "{{FOLDER}}\\.dockerignore",
      text: "# Quayside wrote this for a Node.js app. What's listed here stays out of the image's build.\n.git\n.env*\n!.env.example\n**/.DS_Store\n.vs\n.vscode\n.idea\nDockerfile*\n.dockerignore\ncompose*.y*ml\ndocker-compose*.y*ml\n*.log\n**/node_modules\nnpm-debug.log*\nyarn-error.log*\ncoverage\n.turbo\n",
      state: "new",
      current: null,
      diff: [],
    },
    {
      name: "compose.yaml",
      path: "{{FOLDER}}\\compose.yaml",
      text: "# Quayside wrote this for a Node.js app. Run it on Quayside's Apps page, or with docker compose up --watch.\nservices:\n  web:\n    build: .\n    ports:\n      - \"3000:3000\"\n    env_file:\n      - path: .env\n        required: false\n    develop:\n      watch:\n        - action: rebuild\n          path: ./package.json\n        - action: rebuild\n          path: ./yarn.lock\n        - action: sync+restart\n          path: .\n          target: /app\n          ignore:\n            - package.json\n            - yarn.lock\n            - Dockerfile\n",
      state: "new",
      current: null,
      diff: [],
    },
  ],
  review: {
    findings: [
      {
        id: "base-not-pinned:4",
        rule: "base-not-pinned",
        category: "security",
        severity: "note",
        line: 4,
        endLine: 4,
        title: "node:26-slim can change under the same tag",
        detail: "Publishers rebuild tags for security fixes, so the same tag can give you a different image later. Pinning the digest makes builds repeatable; a tool such as Dependabot or Renovate keeps it current.",
        fix: "Pin the digest after the tag when you need repeatable builds.",
        snippet: "FROM node:26-slim@sha256:<digest>",
        dockerCheck: null,
        fixable: false,
      },
      {
        id: "base-not-pinned:12",
        rule: "base-not-pinned",
        category: "security",
        severity: "note",
        line: 12,
        endLine: 12,
        title: "node:26-slim can change under the same tag",
        detail: "Publishers rebuild tags for security fixes, so the same tag can give you a different image later. Pinning the digest makes builds repeatable; a tool such as Dependabot or Renovate keeps it current.",
        fix: "Pin the digest after the tag when you need repeatable builds.",
        snippet: "FROM node:26-slim@sha256:<digest>",
        dockerCheck: null,
        fixable: false,
      },
    ],
    instructions: [
      { keyword: "FROM", line: 4, endLine: 4, stage: 0 },
      { keyword: "WORKDIR", line: 5, endLine: 5, stage: 0 },
      { keyword: "RUN", line: 6, endLine: 7, stage: 0 },
      { keyword: "COPY", line: 8, endLine: 8, stage: 0 },
      { keyword: "RUN", line: 9, endLine: 10, stage: 0 },
      { keyword: "FROM", line: 12, endLine: 12, stage: 1 },
      { keyword: "WORKDIR", line: 13, endLine: 13, stage: 1 },
      { keyword: "ENV", line: 14, endLine: 14, stage: 1 },
      { keyword: "COPY", line: 15, endLine: 15, stage: 1 },
      { keyword: "COPY", line: 16, endLine: 16, stage: 1 },
      { keyword: "USER", line: 17, endLine: 17, stage: 1 },
      { keyword: "EXPOSE", line: 18, endLine: 18, stage: 1 },
      { keyword: "HEALTHCHECK", line: 19, endLine: 20, stage: 1 },
      { keyword: "CMD", line: 21, endLine: 21, stage: 1 },
    ],
    stages: [
      { index: 0, name: "deps", base: "node:26-slim", line: 4, fromStage: null, copiesFrom: [], image: "node:26-slim", isFinal: false },
      { index: 1, name: null, base: "node:26-slim", line: 12, fromStage: null, copiesFrom: [0], image: "node:26-slim", isFinal: true },
    ],
  },
  watch: [
    { action: "rebuild", path: "./package.json", target: null, ignore: [], why: "package.json lists the app's dependencies, so a change reinstalls them in a new image." },
    { action: "rebuild", path: "./yarn.lock", target: null, ignore: [], why: "yarn.lock lists the app's dependencies, so a change reinstalls them in a new image." },
    {
      action: "sync+restart",
      path: ".",
      target: "/app",
      ignore: ["package.json", "yarn.lock", "Dockerfile"],
      why: "{{NAME}} is copied to /app, so changes are copied straight in and the container restarts to load them. Use sync instead if the app reloads changes by itself (nodemon, --reload and the like).",
    },
  ],
  scanned: 214,
  truncated: false,
  tookMs: 3,
};

/** The compose.yaml catalog has of its own in w1-containerize-existing, and how the draft changes it. */
export const YOUR_COMPOSE = "services:\n  catalog:\n    build: .\n    ports:\n      - \"3000:3000\"\n    environment:\n      - NODE_ENV=development\n";
export const YOUR_COMPOSE_CHANGE: Pick<ProposedFile, "state" | "current" | "diff"> = {
  state: "changed",
  current: "d62fb8b316ab5c50",
  diff: [
    { kind: "add", old: null, new: 1, text: "# Quayside wrote this for a Node.js app. Run it on Quayside's Apps page, or with docker compose up --watch." },
    { kind: "context", old: 1, new: 2, text: "services:" },
    { kind: "remove", old: 2, new: null, text: "  catalog:" },
    { kind: "add", old: null, new: 3, text: "  web:" },
    { kind: "context", old: 3, new: 4, text: "    build: ." },
    { kind: "context", old: 4, new: 5, text: "    ports:" },
    { kind: "context", old: 5, new: 6, text: "      - \"3000:3000\"" },
    { kind: "remove", old: 6, new: null, text: "    environment:" },
    { kind: "remove", old: 7, new: null, text: "      - NODE_ENV=development" },
    { kind: "add", old: null, new: 7, text: "    env_file:" },
    { kind: "add", old: null, new: 8, text: "      - path: .env" },
    { kind: "add", old: null, new: 9, text: "        required: false" },
    { kind: "add", old: null, new: 10, text: "    develop:" },
    { kind: "add", old: null, new: 11, text: "      watch:" },
    { kind: "add", old: null, new: 12, text: "        - action: rebuild" },
    { kind: "add", old: null, new: 13, text: "          path: ./package.json" },
    { kind: "add", old: null, new: 14, text: "        - action: rebuild" },
    { kind: "add", old: null, new: 15, text: "          path: ./yarn.lock" },
    { kind: "add", old: null, new: 16, text: "        - action: sync+restart" },
    { kind: "add", old: null, new: 17, text: "          path: ." },
    { kind: "add", old: null, new: 18, text: "          target: /app" },
    { kind: "add", old: null, new: 19, text: "          ignore:" },
    { kind: "add", old: null, new: 20, text: "            - package.json" },
    { kind: "add", old: null, new: 21, text: "            - yarn.lock" },
    { kind: "add", old: null, new: 22, text: "            - Dockerfile" },
  ],
};

/** Refine with AI's answer as it streams, its prose, and its edit blocks made on the drafts. */
export const REFINE_ANSWER = "The drafts fit {{NAME}}: Express serves public/ and /api/products from one process on port 3000.\n\nThe health check only opens a connection, which succeeds even when Express is stuck; asking for /api/products fails then. Nothing restarts the app after a crash either, so compose.yaml gets a restart policy.\n\nFile: Dockerfile\n<<<<<<< FIND\n    CMD [\"node\", \"-e\", \"require('net').connect(3000, '127.0.0.1').on('connect', () => process.exit(0)).on('error', () => process.exit(1))\"]\n=======\n    CMD [\"node\", \"-e\", \"fetch('http://127.0.0.1:3000/api/products').then((r) => process.exit(r.ok ? 0 : 1), () => process.exit(1))\"]\n>>>>>>> REPLACE\n\nFile: compose.yaml\n<<<<<<< FIND\n    build: .\n=======\n    build: .\n    restart: unless-stopped\n>>>>>>> REPLACE";
export const REFINE_PROSE = "The drafts fit {{NAME}}: Express serves public/ and /api/products from one process on port 3000.\n\nThe health check only opens a connection, which succeeds even when Express is stuck; asking for /api/products fails then. Nothing restarts the app after a crash either, so compose.yaml gets a restart policy.";
export const REFINED: Refinement = {
  files: [
    {
      name: "Dockerfile",
      text: "# Quayside wrote this Dockerfile for an Express app on Node.js 26. Change anything you like.\n\n# Production dependencies install in their own stage, so editing code doesn't reinstall them.\nFROM node:26-slim AS deps\nWORKDIR /app\nRUN --mount=type=cache,target=/root/.npm \\\n    npm install --global --force corepack && corepack enable\nCOPY package.json yarn.lock ./\nRUN --mount=type=cache,target=/usr/local/share/.cache/yarn \\\n    yarn install --frozen-lockfile --production\n\nFROM node:26-slim\nWORKDIR /app\nENV NODE_ENV=production\nCOPY --from=deps /app/node_modules ./node_modules\nCOPY . .\nUSER node\nEXPOSE 3000\nHEALTHCHECK --interval=30s --timeout=5s --start-period=15s --retries=3 \\\n    CMD [\"node\", \"-e\", \"fetch('http://127.0.0.1:3000/api/products').then((r) => process.exit(r.ok ? 0 : 1), () => process.exit(1))\"]\nCMD [\"node\", \"./bin/www\"]\n",
      diff: [
        { kind: "context", old: 17, new: 17, text: "USER node" },
        { kind: "context", old: 18, new: 18, text: "EXPOSE 3000" },
        { kind: "context", old: 19, new: 19, text: "HEALTHCHECK --interval=30s --timeout=5s --start-period=15s --retries=3 \\" },
        {
          kind: "remove",
          old: 20,
          new: null,
          text: "    CMD [\"node\", \"-e\", \"require('net').connect(3000, '127.0.0.1').on('connect', () => process.exit(0)).on('error', () => process.exit(1))\"]",
        },
        {
          kind: "add",
          old: null,
          new: 20,
          text: "    CMD [\"node\", \"-e\", \"fetch('http://127.0.0.1:3000/api/products').then((r) => process.exit(r.ok ? 0 : 1), () => process.exit(1))\"]",
        },
        { kind: "context", old: 21, new: 21, text: "CMD [\"node\", \"./bin/www\"]" },
      ],
      state: "new",
      current: null,
      replaces: [],
    },
    {
      name: "compose.yaml",
      text: "# Quayside wrote this for a Node.js app. Run it on Quayside's Apps page, or with docker compose up --watch.\nservices:\n  web:\n    build: .\n    restart: unless-stopped\n    ports:\n      - \"3000:3000\"\n    env_file:\n      - path: .env\n        required: false\n    develop:\n      watch:\n        - action: rebuild\n          path: ./package.json\n        - action: rebuild\n          path: ./yarn.lock\n        - action: sync+restart\n          path: .\n          target: /app\n          ignore:\n            - package.json\n            - yarn.lock\n            - Dockerfile\n",
      diff: [
        { kind: "context", old: 2, new: 2, text: "services:" },
        { kind: "context", old: 3, new: 3, text: "  web:" },
        { kind: "context", old: 4, new: 4, text: "    build: ." },
        { kind: "add", old: null, new: 5, text: "    restart: unless-stopped" },
        { kind: "context", old: 5, new: 6, text: "    ports:" },
        { kind: "context", old: 6, new: 7, text: "      - \"3000:3000\"" },
        { kind: "context", old: 7, new: 8, text: "    env_file:" },
      ],
      state: "new",
      current: null,
      replaces: [],
    },
  ],
  skipped: [],
  problems: 0,
  warnings: 0,
  review: {
    findings: [
      {
        id: "base-not-pinned:4",
        rule: "base-not-pinned",
        category: "security",
        severity: "note",
        line: 4,
        endLine: 4,
        title: "node:26-slim can change under the same tag",
        detail: "Publishers rebuild tags for security fixes, so the same tag can give you a different image later. Pinning the digest makes builds repeatable; a tool such as Dependabot or Renovate keeps it current.",
        fix: "Pin the digest after the tag when you need repeatable builds.",
        snippet: "FROM node:26-slim@sha256:<digest>",
        dockerCheck: null,
        fixable: false,
      },
      {
        id: "base-not-pinned:12",
        rule: "base-not-pinned",
        category: "security",
        severity: "note",
        line: 12,
        endLine: 12,
        title: "node:26-slim can change under the same tag",
        detail: "Publishers rebuild tags for security fixes, so the same tag can give you a different image later. Pinning the digest makes builds repeatable; a tool such as Dependabot or Renovate keeps it current.",
        fix: "Pin the digest after the tag when you need repeatable builds.",
        snippet: "FROM node:26-slim@sha256:<digest>",
        dockerCheck: null,
        fixable: false,
      },
    ],
    instructions: [
      { keyword: "FROM", line: 4, endLine: 4, stage: 0 },
      { keyword: "WORKDIR", line: 5, endLine: 5, stage: 0 },
      { keyword: "RUN", line: 6, endLine: 7, stage: 0 },
      { keyword: "COPY", line: 8, endLine: 8, stage: 0 },
      { keyword: "RUN", line: 9, endLine: 10, stage: 0 },
      { keyword: "FROM", line: 12, endLine: 12, stage: 1 },
      { keyword: "WORKDIR", line: 13, endLine: 13, stage: 1 },
      { keyword: "ENV", line: 14, endLine: 14, stage: 1 },
      { keyword: "COPY", line: 15, endLine: 15, stage: 1 },
      { keyword: "COPY", line: 16, endLine: 16, stage: 1 },
      { keyword: "USER", line: 17, endLine: 17, stage: 1 },
      { keyword: "EXPOSE", line: 18, endLine: 18, stage: 1 },
      { keyword: "HEALTHCHECK", line: 19, endLine: 20, stage: 1 },
      { keyword: "CMD", line: 21, endLine: 21, stage: 1 },
    ],
    stages: [
      { index: 0, name: "deps", base: "node:26-slim", line: 4, fromStage: null, copiesFrom: [], image: "node:26-slim", isFinal: false },
      { index: 1, name: null, base: "node:26-slim", line: 12, fromStage: null, copiesFrom: [0], image: "node:26-slim", isFinal: true },
    ],
  },
};

/** The refined compose.yaml against the one catalog has in w1-containerize-existing. */
export const REFINED_OVER_YOURS: Pick<Refinement["files"][number], "state" | "current" | "replaces"> = {
  state: "changed",
  current: "d62fb8b316ab5c50",
  replaces: [
    { kind: "add", old: null, new: 1, text: "# Quayside wrote this for a Node.js app. Run it on Quayside's Apps page, or with docker compose up --watch." },
    { kind: "context", old: 1, new: 2, text: "services:" },
    { kind: "remove", old: 2, new: null, text: "  catalog:" },
    { kind: "add", old: null, new: 3, text: "  web:" },
    { kind: "context", old: 3, new: 4, text: "    build: ." },
    { kind: "add", old: null, new: 5, text: "    restart: unless-stopped" },
    { kind: "context", old: 4, new: 6, text: "    ports:" },
    { kind: "context", old: 5, new: 7, text: "      - \"3000:3000\"" },
    { kind: "remove", old: 6, new: null, text: "    environment:" },
    { kind: "remove", old: 7, new: null, text: "      - NODE_ENV=development" },
    { kind: "add", old: null, new: 8, text: "    env_file:" },
    { kind: "add", old: null, new: 9, text: "      - path: .env" },
    { kind: "add", old: null, new: 10, text: "        required: false" },
    { kind: "add", old: null, new: 11, text: "    develop:" },
    { kind: "add", old: null, new: 12, text: "      watch:" },
    { kind: "add", old: null, new: 13, text: "        - action: rebuild" },
    { kind: "add", old: null, new: 14, text: "          path: ./package.json" },
    { kind: "add", old: null, new: 15, text: "        - action: rebuild" },
    { kind: "add", old: null, new: 16, text: "          path: ./yarn.lock" },
    { kind: "add", old: null, new: 17, text: "        - action: sync+restart" },
    { kind: "add", old: null, new: 18, text: "          path: ." },
    { kind: "add", old: null, new: 19, text: "          target: /app" },
    { kind: "add", old: null, new: 20, text: "          ignore:" },
    { kind: "add", old: null, new: 21, text: "            - package.json" },
    { kind: "add", old: null, new: 22, text: "            - yarn.lock" },
    { kind: "add", old: null, new: 23, text: "            - Dockerfile" },
  ],
};

export const API: Proposal = {
  folder: "{{FOLDER}}",
  name: "{{NAME}}",
  report: {
    stack: "go",
    label: "Go",
    framework: null,
    version: { value: "1.24", from: "go.mod" },
    tool: { value: "Go modules", from: "go.mod" },
    entry: { value: "go build ./cmd/inventory", from: "cmd/inventory/main.go" },
    port: { value: "8080", from: "cmd/inventory/main.go" },
    evidence: [{ file: "go.mod", says: "module example.com/inventory" }, { file: "go.mod", says: "needs Go 1.24" }, { file: "cmd/inventory/main.go", says: "listens on port 8080" }],
    notes: ["go.mod asks for Go 1.24 or newer, so the image builds with Go 1.27, the newest release."],
    apps: [],
  },
  subprojects: [],
  bases: [
    {
      id: "distroless",
      label: "Distroless",
      image: "gcr.io/distroless/static-debian13:nonroot",
      detail: "Only the program, CA certificates and time zones, as a non-root user. No shell, so no health check.",
    },
    { id: "alpine", label: "Alpine", image: "alpine:3.25", detail: "A small image with a shell, for docker exec and a health check." },
  ],
  base: "distroless",
  project: null,
  port: 8080,
  service: "web",
  files: [
    {
      name: "Dockerfile",
      path: "{{FOLDER}}\\Dockerfile",
      text: "# Quayside wrote this Dockerfile for a Go 1.24 app. Change anything you like.\n\n# Compile a static binary; the module download is cached between builds.\nFROM golang:1.27 AS build\nWORKDIR /src\nCOPY go.mod ./\nRUN --mount=type=cache,target=/go/pkg/mod \\\n    go mod download\nCOPY . .\nRUN --mount=type=cache,target=/go/pkg/mod --mount=type=cache,target=/root/.cache/go-build \\\n    CGO_ENABLED=0 go build -trimpath -ldflags=\"-s -w\" -o /out/app ./cmd/inventory\n\nFROM gcr.io/distroless/static-debian13:nonroot\nCOPY --from=build /out/app /app\nEXPOSE 8080\nENTRYPOINT [\"/app\"]\n",
      state: "new",
      current: null,
      diff: [],
    },
    {
      name: ".dockerignore",
      path: "{{FOLDER}}\\.dockerignore",
      text: "# Quayside wrote this for a Go app. What's listed here stays out of the image's build.\n.git\n.env*\n!.env.example\n**/.DS_Store\n.vs\n.vscode\n.idea\nDockerfile*\n.dockerignore\ncompose*.y*ml\ndocker-compose*.y*ml\n*.log\nbin\n*.test\ncoverage.out\n",
      state: "new",
      current: null,
      diff: [],
    },
    {
      name: "compose.yaml",
      path: "{{FOLDER}}\\compose.yaml",
      text: "# Quayside wrote this for a Go app. Run it on Quayside's Apps page, or with docker compose up --watch.\nservices:\n  web:\n    build: .\n    ports:\n      - \"8080:8080\"\n    env_file:\n      - path: .env\n        required: false\n    develop:\n      watch:\n        - action: rebuild\n          path: .\n",
      state: "new",
      current: null,
      diff: [],
    },
  ],
  review: {
    findings: [
      {
        id: "base-not-pinned:4",
        rule: "base-not-pinned",
        category: "security",
        severity: "note",
        line: 4,
        endLine: 4,
        title: "golang:1.27 can change under the same tag",
        detail: "Publishers rebuild tags for security fixes, so the same tag can give you a different image later. Pinning the digest makes builds repeatable; a tool such as Dependabot or Renovate keeps it current.",
        fix: "Pin the digest after the tag when you need repeatable builds.",
        snippet: "FROM golang:1.27@sha256:<digest>",
        dockerCheck: null,
        fixable: false,
      },
      {
        id: "base-not-pinned:13",
        rule: "base-not-pinned",
        category: "security",
        severity: "note",
        line: 13,
        endLine: 13,
        title: "gcr.io/distroless/static-debian13:nonroot can change under the same tag",
        detail: "Publishers rebuild tags for security fixes, so the same tag can give you a different image later. Pinning the digest makes builds repeatable; a tool such as Dependabot or Renovate keeps it current.",
        fix: "Pin the digest after the tag when you need repeatable builds.",
        snippet: "FROM gcr.io/distroless/static-debian13:nonroot@sha256:<digest>",
        dockerCheck: null,
        fixable: false,
      },
    ],
    instructions: [
      { keyword: "FROM", line: 4, endLine: 4, stage: 0 },
      { keyword: "WORKDIR", line: 5, endLine: 5, stage: 0 },
      { keyword: "COPY", line: 6, endLine: 6, stage: 0 },
      { keyword: "RUN", line: 7, endLine: 8, stage: 0 },
      { keyword: "COPY", line: 9, endLine: 9, stage: 0 },
      { keyword: "RUN", line: 10, endLine: 11, stage: 0 },
      { keyword: "FROM", line: 13, endLine: 13, stage: 1 },
      { keyword: "COPY", line: 14, endLine: 14, stage: 1 },
      { keyword: "EXPOSE", line: 15, endLine: 15, stage: 1 },
      { keyword: "ENTRYPOINT", line: 16, endLine: 16, stage: 1 },
    ],
    stages: [
      { index: 0, name: "build", base: "golang:1.27", line: 4, fromStage: null, copiesFrom: [], image: "golang:1.27", isFinal: false },
      {
        index: 1,
        name: null,
        base: "gcr.io/distroless/static-debian13:nonroot",
        line: 13,
        fromStage: null,
        copiesFrom: [0],
        image: "gcr.io/distroless/static-debian13:nonroot",
        isFinal: true,
      },
    ],
  },
  watch: [{ action: "rebuild", path: ".", target: null, ignore: [], why: "Go code is compiled into the image, so any change to it rebuilds the image." }],
  scanned: 38,
  truncated: false,
  tookMs: 2,
};

/** shop, a .NET solution, with Shop.Api chosen (the default) and with Shop.Worker chosen. */
export const SHOP: Proposal = {
  "folder": "{{FOLDER}}",
  "name": "{{NAME}}",
  "report": {
    "stack": "dotnet",
    "label": ".NET",
    "framework": "ASP.NET Core",
    "version": {
      "value": "10.0",
      "from": "src/Shop.Api/Shop.Api.csproj"
    },
    "tool": {
      "value": "dotnet",
      "from": "src/Shop.Api/Shop.Api.csproj"
    },
    "entry": {
      "value": "dotnet Shop.Api.dll",
      "from": "src/Shop.Api/Shop.Api.csproj"
    },
    "port": {
      "value": "8080",
      "from": null
    },
    "evidence": [
      {
        "file": "src/Shop.Api/Shop.Api.csproj",
        "says": "uses Microsoft.NET.Sdk.Web"
      },
      {
        "file": "src/Shop.Api/Shop.Api.csproj",
        "says": "targets net10.0"
      },
      {
        "file": "Shop.slnx",
        "says": "lists 5 projects"
      },
      {
        "file": "src/Shop.Api/Shop.Api.csproj",
        "says": "is one of 2 apps; Quayside picked it because it serves web requests"
      }
    ],
    "notes": [],
    "apps": [
      {
        "path": "src/Shop.Api/Shop.Api.csproj",
        "detail": "ASP.NET Core project"
      },
      {
        "path": "src/Shop.Worker/Shop.Worker.csproj",
        "detail": "Worker project"
      }
    ]
  },
  "subprojects": [],
  "bases": [
    {
      "id": "debian",
      "label": "Debian",
      "image": "mcr.microsoft.com/dotnet/aspnet:10.0",
      "detail": "Microsoft's default runtime image."
    },
    {
      "id": "alpine",
      "label": "Alpine",
      "image": "mcr.microsoft.com/dotnet/aspnet:10.0-alpine",
      "detail": "Smaller, with musl libc."
    },
    {
      "id": "chiseled",
      "label": "Chiseled",
      "image": "mcr.microsoft.com/dotnet/aspnet:10.0-noble-chiseled",
      "detail": "Ubuntu with only what .NET needs: no shell or package manager."
    }
  ],
  "base": "debian",
  "project": "src/Shop.Api/Shop.Api.csproj",
  "port": 8080,
  "service": "web",
  "files": [
    {
      "name": "Dockerfile",
      "path": "{{FOLDER}}\\Dockerfile",
      "text": "# Quayside wrote this Dockerfile for an ASP.NET Core app on .NET 10.0. Change anything you like.\n\n# Restore NuGet packages first, so they're only fetched again when a project file changes.\nFROM mcr.microsoft.com/dotnet/sdk:10.0 AS build\nWORKDIR /src\nCOPY Directory.Build.props ./\nCOPY src/Shop.Api/Shop.Api.csproj src/Shop.Api/\nCOPY src/Shop.Core/Shop.Core.csproj src/Shop.Core/\nCOPY src/Shop.Domain/Shop.Domain.csproj src/Shop.Domain/\nRUN --mount=type=cache,target=/root/.nuget/packages \\\n    dotnet restore src/Shop.Api/Shop.Api.csproj\nCOPY . .\nRUN --mount=type=cache,target=/root/.nuget/packages \\\n    dotnet publish src/Shop.Api/Shop.Api.csproj --configuration Release --no-restore --output /app\n\nFROM mcr.microsoft.com/dotnet/aspnet:10.0\nWORKDIR /app\nCOPY --from=build /app ./\nUSER $APP_UID\nEXPOSE 8080\nENTRYPOINT [\"dotnet\", \"Shop.Api.dll\"]\n",
      "state": "new",
      "current": null,
      "diff": []
    },
    {
      "name": ".dockerignore",
      "path": "{{FOLDER}}\\.dockerignore",
      "text": "# Quayside wrote this for a .NET app. What's listed here stays out of the image's build.\n.git\n.env*\n!.env.example\n**/.DS_Store\n.vs\n.vscode\n.idea\nDockerfile*\n.dockerignore\ncompose*.y*ml\ndocker-compose*.y*ml\n*.log\n**/bin\n**/obj\n**/*.user\nTestResults\n",
      "state": "new",
      "current": null,
      "diff": []
    },
    {
      "name": "compose.yaml",
      "path": "{{FOLDER}}\\compose.yaml",
      "text": "# Quayside wrote this for a .NET app. Run it on Quayside's Apps page, or with docker compose up --watch.\nservices:\n  web:\n    build: .\n    ports:\n      - \"8080:8080\"\n    env_file:\n      - path: .env\n        required: false\n    develop:\n      watch:\n        - action: rebuild\n          path: .\n",
      "state": "new",
      "current": null,
      "diff": []
    }
  ],
  "review": {
    "findings": [
      {
        "id": "base-not-pinned:4",
        "rule": "base-not-pinned",
        "category": "security",
        "severity": "note",
        "line": 4,
        "endLine": 4,
        "title": "mcr.microsoft.com/dotnet/sdk:10.0 can change under the same tag",
        "detail": "Publishers rebuild tags for security fixes, so the same tag can give you a different image later. Pinning the digest makes builds repeatable; a tool such as Dependabot or Renovate keeps it current.",
        "fix": "Pin the digest after the tag when you need repeatable builds.",
        "snippet": "FROM mcr.microsoft.com/dotnet/sdk:10.0@sha256:<digest>",
        "dockerCheck": null,
        "fixable": false
      },
      {
        "id": "base-not-pinned:16",
        "rule": "base-not-pinned",
        "category": "security",
        "severity": "note",
        "line": 16,
        "endLine": 16,
        "title": "mcr.microsoft.com/dotnet/aspnet:10.0 can change under the same tag",
        "detail": "Publishers rebuild tags for security fixes, so the same tag can give you a different image later. Pinning the digest makes builds repeatable; a tool such as Dependabot or Renovate keeps it current.",
        "fix": "Pin the digest after the tag when you need repeatable builds.",
        "snippet": "FROM mcr.microsoft.com/dotnet/aspnet:10.0@sha256:<digest>",
        "dockerCheck": null,
        "fixable": false
      }
    ],
    "instructions": [
      {
        "keyword": "FROM",
        "line": 4,
        "endLine": 4,
        "stage": 0
      },
      {
        "keyword": "WORKDIR",
        "line": 5,
        "endLine": 5,
        "stage": 0
      },
      {
        "keyword": "COPY",
        "line": 6,
        "endLine": 6,
        "stage": 0
      },
      {
        "keyword": "COPY",
        "line": 7,
        "endLine": 7,
        "stage": 0
      },
      {
        "keyword": "COPY",
        "line": 8,
        "endLine": 8,
        "stage": 0
      },
      {
        "keyword": "COPY",
        "line": 9,
        "endLine": 9,
        "stage": 0
      },
      {
        "keyword": "RUN",
        "line": 10,
        "endLine": 11,
        "stage": 0
      },
      {
        "keyword": "COPY",
        "line": 12,
        "endLine": 12,
        "stage": 0
      },
      {
        "keyword": "RUN",
        "line": 13,
        "endLine": 14,
        "stage": 0
      },
      {
        "keyword": "FROM",
        "line": 16,
        "endLine": 16,
        "stage": 1
      },
      {
        "keyword": "WORKDIR",
        "line": 17,
        "endLine": 17,
        "stage": 1
      },
      {
        "keyword": "COPY",
        "line": 18,
        "endLine": 18,
        "stage": 1
      },
      {
        "keyword": "USER",
        "line": 19,
        "endLine": 19,
        "stage": 1
      },
      {
        "keyword": "EXPOSE",
        "line": 20,
        "endLine": 20,
        "stage": 1
      },
      {
        "keyword": "ENTRYPOINT",
        "line": 21,
        "endLine": 21,
        "stage": 1
      }
    ],
    "stages": [
      {
        "index": 0,
        "name": "build",
        "base": "mcr.microsoft.com/dotnet/sdk:10.0",
        "line": 4,
        "fromStage": null,
        "copiesFrom": [],
        "image": "mcr.microsoft.com/dotnet/sdk:10.0",
        "isFinal": false
      },
      {
        "index": 1,
        "name": null,
        "base": "mcr.microsoft.com/dotnet/aspnet:10.0",
        "line": 16,
        "fromStage": null,
        "copiesFrom": [
          0
        ],
        "image": "mcr.microsoft.com/dotnet/aspnet:10.0",
        "isFinal": true
      }
    ]
  },
  "watch": [
    {
      "action": "rebuild",
      "path": ".",
      "target": null,
      "ignore": [],
      "why": ".NET code is compiled into the image, so any change to it rebuilds the image."
    }
  ],
  "scanned": 23,
  "truncated": false,
  "tookMs": 2
};

export const SHOP_WORKER: Proposal = {
  "folder": "{{FOLDER}}",
  "name": "{{NAME}}",
  "report": {
    "stack": "dotnet",
    "label": ".NET",
    "framework": "Worker",
    "version": {
      "value": "10.0",
      "from": "src/Shop.Worker/Shop.Worker.csproj"
    },
    "tool": {
      "value": "dotnet",
      "from": "src/Shop.Worker/Shop.Worker.csproj"
    },
    "entry": {
      "value": "dotnet Shop.Worker.dll",
      "from": "src/Shop.Worker/Shop.Worker.csproj"
    },
    "port": null,
    "evidence": [
      {
        "file": "src/Shop.Worker/Shop.Worker.csproj",
        "says": "uses Microsoft.NET.Sdk.Worker"
      },
      {
        "file": "src/Shop.Worker/Shop.Worker.csproj",
        "says": "targets net10.0"
      },
      {
        "file": "Shop.slnx",
        "says": "lists 5 projects"
      },
      {
        "file": "src/Shop.Worker/Shop.Worker.csproj",
        "says": "is the one you chose of 2 apps"
      }
    ],
    "notes": [],
    "apps": [
      {
        "path": "src/Shop.Api/Shop.Api.csproj",
        "detail": "ASP.NET Core project"
      },
      {
        "path": "src/Shop.Worker/Shop.Worker.csproj",
        "detail": "Worker project"
      }
    ]
  },
  "subprojects": [],
  "bases": [
    {
      "id": "debian",
      "label": "Debian",
      "image": "mcr.microsoft.com/dotnet/runtime:10.0",
      "detail": "Microsoft's default runtime image."
    },
    {
      "id": "alpine",
      "label": "Alpine",
      "image": "mcr.microsoft.com/dotnet/runtime:10.0-alpine",
      "detail": "Smaller, with musl libc."
    },
    {
      "id": "chiseled",
      "label": "Chiseled",
      "image": "mcr.microsoft.com/dotnet/runtime:10.0-noble-chiseled",
      "detail": "Ubuntu with only what .NET needs: no shell or package manager."
    }
  ],
  "base": "debian",
  "project": "src/Shop.Worker/Shop.Worker.csproj",
  "port": null,
  "service": "app",
  "files": [
    {
      "name": "Dockerfile",
      "path": "{{FOLDER}}\\Dockerfile",
      "text": "# Quayside wrote this Dockerfile for a Worker app on .NET 10.0. Change anything you like.\n\n# Restore NuGet packages first, so they're only fetched again when a project file changes.\nFROM mcr.microsoft.com/dotnet/sdk:10.0 AS build\nWORKDIR /src\nCOPY Directory.Build.props ./\nCOPY src/Shop.Worker/Shop.Worker.csproj src/Shop.Worker/\nCOPY src/Shop.Core/Shop.Core.csproj src/Shop.Core/\nCOPY src/Shop.Domain/Shop.Domain.csproj src/Shop.Domain/\nRUN --mount=type=cache,target=/root/.nuget/packages \\\n    dotnet restore src/Shop.Worker/Shop.Worker.csproj\nCOPY . .\nRUN --mount=type=cache,target=/root/.nuget/packages \\\n    dotnet publish src/Shop.Worker/Shop.Worker.csproj --configuration Release --no-restore --output /app\n\nFROM mcr.microsoft.com/dotnet/runtime:10.0\nWORKDIR /app\nCOPY --from=build /app ./\nUSER $APP_UID\nENTRYPOINT [\"dotnet\", \"Shop.Worker.dll\"]\n",
      "state": "new",
      "current": null,
      "diff": []
    },
    {
      "name": ".dockerignore",
      "path": "{{FOLDER}}\\.dockerignore",
      "text": "# Quayside wrote this for a .NET app. What's listed here stays out of the image's build.\n.git\n.env*\n!.env.example\n**/.DS_Store\n.vs\n.vscode\n.idea\nDockerfile*\n.dockerignore\ncompose*.y*ml\ndocker-compose*.y*ml\n*.log\n**/bin\n**/obj\n**/*.user\nTestResults\n",
      "state": "new",
      "current": null,
      "diff": []
    },
    {
      "name": "compose.yaml",
      "path": "{{FOLDER}}\\compose.yaml",
      "text": "# Quayside wrote this for a .NET app. Run it on Quayside's Apps page, or with docker compose up --watch.\nservices:\n  app:\n    build: .\n    env_file:\n      - path: .env\n        required: false\n    develop:\n      watch:\n        - action: rebuild\n          path: .\n",
      "state": "new",
      "current": null,
      "diff": []
    }
  ],
  "review": {
    "findings": [
      {
        "id": "base-not-pinned:4",
        "rule": "base-not-pinned",
        "category": "security",
        "severity": "note",
        "line": 4,
        "endLine": 4,
        "title": "mcr.microsoft.com/dotnet/sdk:10.0 can change under the same tag",
        "detail": "Publishers rebuild tags for security fixes, so the same tag can give you a different image later. Pinning the digest makes builds repeatable; a tool such as Dependabot or Renovate keeps it current.",
        "fix": "Pin the digest after the tag when you need repeatable builds.",
        "snippet": "FROM mcr.microsoft.com/dotnet/sdk:10.0@sha256:<digest>",
        "dockerCheck": null,
        "fixable": false
      },
      {
        "id": "base-not-pinned:16",
        "rule": "base-not-pinned",
        "category": "security",
        "severity": "note",
        "line": 16,
        "endLine": 16,
        "title": "mcr.microsoft.com/dotnet/runtime:10.0 can change under the same tag",
        "detail": "Publishers rebuild tags for security fixes, so the same tag can give you a different image later. Pinning the digest makes builds repeatable; a tool such as Dependabot or Renovate keeps it current.",
        "fix": "Pin the digest after the tag when you need repeatable builds.",
        "snippet": "FROM mcr.microsoft.com/dotnet/runtime:10.0@sha256:<digest>",
        "dockerCheck": null,
        "fixable": false
      }
    ],
    "instructions": [
      {
        "keyword": "FROM",
        "line": 4,
        "endLine": 4,
        "stage": 0
      },
      {
        "keyword": "WORKDIR",
        "line": 5,
        "endLine": 5,
        "stage": 0
      },
      {
        "keyword": "COPY",
        "line": 6,
        "endLine": 6,
        "stage": 0
      },
      {
        "keyword": "COPY",
        "line": 7,
        "endLine": 7,
        "stage": 0
      },
      {
        "keyword": "COPY",
        "line": 8,
        "endLine": 8,
        "stage": 0
      },
      {
        "keyword": "COPY",
        "line": 9,
        "endLine": 9,
        "stage": 0
      },
      {
        "keyword": "RUN",
        "line": 10,
        "endLine": 11,
        "stage": 0
      },
      {
        "keyword": "COPY",
        "line": 12,
        "endLine": 12,
        "stage": 0
      },
      {
        "keyword": "RUN",
        "line": 13,
        "endLine": 14,
        "stage": 0
      },
      {
        "keyword": "FROM",
        "line": 16,
        "endLine": 16,
        "stage": 1
      },
      {
        "keyword": "WORKDIR",
        "line": 17,
        "endLine": 17,
        "stage": 1
      },
      {
        "keyword": "COPY",
        "line": 18,
        "endLine": 18,
        "stage": 1
      },
      {
        "keyword": "USER",
        "line": 19,
        "endLine": 19,
        "stage": 1
      },
      {
        "keyword": "ENTRYPOINT",
        "line": 20,
        "endLine": 20,
        "stage": 1
      }
    ],
    "stages": [
      {
        "index": 0,
        "name": "build",
        "base": "mcr.microsoft.com/dotnet/sdk:10.0",
        "line": 4,
        "fromStage": null,
        "copiesFrom": [],
        "image": "mcr.microsoft.com/dotnet/sdk:10.0",
        "isFinal": false
      },
      {
        "index": 1,
        "name": null,
        "base": "mcr.microsoft.com/dotnet/runtime:10.0",
        "line": 16,
        "fromStage": null,
        "copiesFrom": [
          0
        ],
        "image": "mcr.microsoft.com/dotnet/runtime:10.0",
        "isFinal": true
      }
    ]
  },
  "watch": [
    {
      "action": "rebuild",
      "path": ".",
      "target": null,
      "ignore": [],
      "why": ".NET code is compiled into the image, so any change to it rebuilds the image."
    }
  ],
  "scanned": 23,
  "truncated": false,
  "tookMs": 2
};
