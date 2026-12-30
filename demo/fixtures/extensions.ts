/**
 * Three installed extensions and a slice of Docker Hub's catalog. The extension's frame shows a
 * still page standing in for Disk Usage's UI, from a blob: URL so it shares the demo's origin.
 */
import type { CatalogEntry, Extension, ExtensionListing, PreparedExtension } from "../../src/lib/extensions";

const day = 86_400_000;
const now = Date.now();

function logo(letter: string, color: string): string {
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 40"><rect width="40" height="40" rx="9" fill="${color}"/><text x="20" y="27" font-family="Segoe UI,Arial" font-size="20" font-weight="700" text-anchor="middle" fill="#fff">${letter}</text></svg>`;
  return `data:image/svg+xml,${encodeURIComponent(svg)}`;
}

export const installed: Extension[] = [
  {
    id: "docker-disk-usage-extension",
    image: "docker/disk-usage-extension:0.2.9",
    title: "Disk Usage",
    description: "Optimize disk space by removing what you don't need.",
    vendor: "Docker Inc.",
    publisherUrl: "https://www.docker.com",
    apiVersion: ">= 0.2.3",
    icon: "hard-drive.svg",
    ui: { title: "Disk usage", src: "index.html", external: false },
    backend: null,
    hostBinaries: [],
    installedMs: now - 3 * day,
  },
  {
    id: "docker-logs-explorer-extension",
    image: "docker/logs-explorer-extension:0.2.6",
    title: "Logs Explorer",
    description: "Search and filter the logs of every container in one place.",
    vendor: "Docker Inc.",
    publisherUrl: "https://www.docker.com",
    apiVersion: ">= 0.2.3",
    icon: "logs.svg",
    ui: { title: "Logs", src: "index.html", external: false },
    backend: null,
    hostBinaries: [],
    installedMs: now - 2 * day,
  },
  {
    id: "portainer-portainer-docker-extension",
    image: "portainer/portainer-docker-extension:2.45.6",
    title: "Portainer",
    description: "Manage containers, images, volumes and stacks with Portainer.",
    vendor: "Portainer.io",
    publisherUrl: "https://www.portainer.io",
    apiVersion: ">= 0.2.2",
    icon: "portainer.svg",
    ui: { title: "Portainer", src: "http://localhost:49000", external: true },
    backend: { compose: "vm/compose.yaml", services: ["portainer"], socket: null, bridgePort: null },
    hostBinaries: [],
    installedMs: now - day,
  },
];

export const icons: Record<string, string> = {
  "docker-disk-usage-extension": logo("D", "#1d63ed"),
  "docker-logs-explorer-extension": logo("L", "#0b7a75"),
  "portainer-portainer-docker-extension": logo("P", "#13bef9"),
};

const entry = (image: string, title: string, publisher: string, description: string, rounded: string, pulls: number | null, reviewed: boolean, color: string, categories: string[] = []): CatalogEntry => ({
  image,
  title,
  publisher,
  description,
  logo: logo(title[0], color),
  pulls,
  roundedPulls: { text: rounded, about: about(rounded) },
  reviewed,
  categories,
});

/** What the catalog's figure reads as: 100,000 for "100K+". */
function about(text: string): number {
  const n = parseFloat(text);
  return Math.round(n * (/K/i.test(text) ? 1e3 : /M/i.test(text) ? 1e6 : 1));
}

/**
 * The counts Docker Hub gave on 30 December 2026: its catalog's rounded figure, and the exact count
 * from each repository, as a visit in the last day left them (src-tauri/src/extensions/pulls.rs).
 * Redis Insight's repository isn't on Docker Hub, so it keeps the catalog's figure. Most pulled first.
 */
export const catalog: CatalogEntry[] = [
  entry("docker/disk-usage-extension", "Disk Usage", "Docker Inc.", "Optimize disk space by removing what you don't need.", "100K+", 2_482_628, true, "#1d63ed", ["Utility tools"]),
  entry("portainer/portainer-docker-extension", "Portainer", "Portainer.io", "Manage containers, images, volumes and stacks with Portainer.", "100K+", 1_921_830, true, "#13bef9", ["Container orchestration"]),
  entry("docker/logs-explorer-extension", "Logs Explorer", "Docker Inc.", "Search and filter the logs of every container in one place.", "100K+", 926_511, true, "#0b7a75", ["Utility tools"]),
  entry("aquasec/trivy-docker-extension", "Aqua Trivy", "Aqua Security", "Scan images for vulnerabilities, secrets and misconfigurations.", "100K+", 696_051, true, "#1904da", ["Security"]),
  entry("docker/resource-usage-extension", "Resource Usage", "Docker Inc.", "See which containers use the most CPU and memory.", "100K+", 616_684, true, "#7d2eff", ["Utility tools"]),
  entry("grafana/docker-desktop-extension", "Grafana", "Grafana Labs", "Collect metrics and logs from containers and chart them in Grafana.", "10K+", 87_538, true, "#f46800", ["Monitoring"]),
  entry("ngrok/ngrok-docker-extension", "ngrok", "ngrok", "Put a container's port on the internet with a public URL.", "10K+", 81_776, true, "#1f1e37", ["Networking"]),
  entry("anchore/docker-desktop-extension", "Anchore", "Anchore", "Generate SBOMs and find vulnerabilities with Syft and Grype.", "7.4K", 57_927, false, "#2f7bf6", ["Security"]),
  entry("redis/redis-for-docker-extension", "Redis Insight", "Redis", "Browse keys, run commands and watch your Redis databases.", "10K+", null, true, "#d82c20", ["Databases"]),
];

/** A screenshot standing in for Docker's copy of one. */
function shot(label: string, color: string): string {
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 640 400"><rect width="640" height="400" fill="#f4f6fa"/><rect width="640" height="48" fill="${color}"/><rect x="32" y="88" width="360" height="20" rx="4" fill="#c9d1de"/><rect x="32" y="128" width="576" height="200" rx="8" fill="#e3e8f0"/><text x="320" y="238" font-family="Segoe UI,Arial" font-size="24" text-anchor="middle" fill="#3b4659">${label}</text></svg>`;
  return `data:image/svg+xml,${encodeURIComponent(svg)}`;
}

/** What an extension's image labels say, for its Marketplace page (src-tauri/src/extensions/listing.rs). */
export function listing(image: string): ExtensionListing {
  const hit = catalog.find((c) => c.image === image);
  const title = hit?.title ?? image;
  const color = image.startsWith("docker/") ? "#1d63ed" : "#13bef9";
  return {
    tag: "latest",
    title,
    vendor: hit?.publisher ?? null,
    summary: hit?.description ?? null,
    details: [
      { kind: "paragraph", text: hit?.description ?? "Adds a tool to Quayside." },
      { kind: "heading", text: "Who might find it useful?" },
      { kind: "item", text: "Anyone who wants to see what their containers and images are doing without leaving the app." },
      { kind: "item", text: "Teams that want one place to clean up, scan or inspect what runs on their engine." },
      { kind: "heading", text: "How it works" },
      { kind: "paragraph", text: "It runs in its own frame and reaches the engine through Quayside's Docker API, as it would in Docker Desktop." },
    ],
    changelog: [
      { kind: "item", text: "Faster first load." },
      { kind: "item", text: "Fixed sorting by size." },
    ],
    screenshots: [
      { url: shot(`${title}: overview`, color), alt: `${title} overview` },
      { url: shot(`${title}: details`, color), alt: `${title} details` },
    ],
    links: [
      { title: "Documentation", url: "https://docs.docker.com/extensions/" },
      { title: "Support", url: "https://github.com/docker/extensions-sdk/issues" },
    ],
    publisherUrl: image.startsWith("docker/") ? "https://www.docker.com" : null,
    source: `https://github.com/${image}`,
    apiVersion: ">= 0.2.3",
    categories: hit?.categories ?? [],
  };
}

export function prepared(image: string): PreparedExtension {
  const repo = image.replace(/:[^:/]+$/, "");
  const hit = catalog.find((c) => c.image === repo);
  const id = repo.replace(/[^a-z0-9]+/gi, "-").toLowerCase();
  return {
    extension: {
      id,
      image: image.includes(":") ? image : `${image}:latest`,
      title: hit?.title ?? repo,
      description: hit?.description ?? null,
      vendor: hit?.publisher ?? null,
      publisherUrl: null,
      apiVersion: ">= 0.2.3",
      icon: null,
      ui: { title: hit?.title ?? repo, src: "index.html", external: false },
      backend: repo.includes("trivy") ? { compose: "vm/compose.yaml", services: ["trivy"], socket: "trivy.sock", bridgePort: 51234 } : null,
      hostBinaries: [],
      installedMs: Date.now(),
    },
    permissions: {
      images: repo.includes("trivy") ? [image, "alpine/socat:1.8.1.3"] : [],
      dockerSocket: repo.includes("trivy"),
      privileged: false,
      ports: [],
      hostAccess: [],
      hostBinaries: [],
      needsDockerCli: false,
    },
    replaces: null,
  };
}

/** A still Disk Usage page for the frame. */
export function frame(): string {
  const rows = [
    ["Images", "6.8 GB", "2.1 GB", 62],
    ["Containers", "412 MB", "96 MB", 12],
    ["Local volumes", "1.9 GB", "640 MB", 22],
    ["Build cache", "940 MB", "940 MB", 4],
  ] as const;
  const bars = rows
    .map(
      ([name, size, free, pct]) =>
        `<div class="row"><div class="name">${name}</div><div class="bar"><span style="width:${pct}%"></span></div><div class="size">${size}</div><div class="free">${free} reclaimable</div></div>`,
    )
    .join("");
  const html = `<!doctype html><html><head><meta charset="utf-8"><style>
    :root{color-scheme:light dark;font-family:"Segoe UI",system-ui,sans-serif}
    body{margin:0;padding:24px 28px;background:light-dark(#fff,#1f2428);color:light-dark(#1b1f23,#e6e8ea)}
    h1{font-size:20px;margin:0 0 4px}p{margin:0 0 20px;color:light-dark(#57606a,#9aa4ad)}
    .total{display:flex;gap:28px;margin-bottom:24px}.total b{display:block;font-size:24px}.total span{color:light-dark(#57606a,#9aa4ad);font-size:13px}
    .row{display:grid;grid-template-columns:140px 1fr 80px 150px;gap:16px;align-items:center;padding:10px 0;border-top:1px solid light-dark(#e1e4e8,#30363d)}
    .bar{height:10px;border-radius:5px;background:light-dark(#eaeef2,#30363d);overflow:hidden}.bar span{display:block;height:100%;background:#1d63ed}
    .size{text-align:right;font-variant-numeric:tabular-nums}.free{color:light-dark(#57606a,#9aa4ad);font-size:13px}
    button{margin-top:20px;padding:8px 14px;border:0;border-radius:6px;background:#1d63ed;color:#fff;font:inherit}
  </style></head><body><h1>Disk usage</h1><p>How much space the engine's images, containers, volumes and build cache take.</p>
  <div class="total"><div><b>10.0 GB</b><span>Used</span></div><div><b>3.8 GB</b><span>Reclaimable</span></div></div>${bars}<button>Clean Up</button></body></html>`;
  frameUrl ??= URL.createObjectURL(new Blob([html], { type: "text/html" }));
  return frameUrl;
}

let frameUrl: string | undefined;
