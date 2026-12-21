import {
  File,
  FileArchive,
  FileAudio,
  FileBadge,
  FileCode,
  FileCog,
  FileImage,
  FileJson,
  FileKey,
  FileLock,
  FileSpreadsheet,
  FileTerminal,
  FileText,
  FileType,
  FileVideo,
  FileSymlink,
  Folder,
  type LucideIcon,
} from "lucide-react";
import type { FileEntry } from "./api";

/** How a file can be shown in the preview pane. */
export type PreviewMode = "text" | "markdown" | "image" | "svg" | "audio" | "video" | "binary";

export interface FileType {
  label: string;
  icon: LucideIcon;
  /** A tone for the icon, from the design tokens. */
  tone: "code" | "data" | "doc" | "media" | "archive" | "secret" | "exec" | "plain" | "folder";
  preview: PreviewMode;
  /** Shiki language id for text previews. */
  lang?: string;
  mime?: string;
}

const code = (label: string, lang: string): FileType => ({ label, icon: FileCode, tone: "code", preview: "text", lang });
const data = (label: string, lang: string, icon: LucideIcon = FileCog): FileType => ({ label, icon, tone: "data", preview: "text", lang });
const image = (label: string, mime: string): FileType => ({ label, icon: FileImage, tone: "media", preview: "image", mime });
const audio = (label: string, mime: string): FileType => ({ label, icon: FileAudio, tone: "media", preview: "audio", mime });
const video = (label: string, mime: string): FileType => ({ label, icon: FileVideo, tone: "media", preview: "video", mime });
const archive = (label: string): FileType => ({ label, icon: FileArchive, tone: "archive", preview: "binary" });

const byExtension: Record<string, FileType> = {
  // Code
  js: code("JavaScript", "javascript"),
  mjs: code("JavaScript", "javascript"),
  cjs: code("JavaScript", "javascript"),
  jsx: code("JavaScript (JSX)", "jsx"),
  ts: code("TypeScript", "typescript"),
  mts: code("TypeScript", "typescript"),
  cts: code("TypeScript", "typescript"),
  tsx: code("TypeScript (TSX)", "tsx"),
  py: code("Python", "python"),
  rb: code("Ruby", "ruby"),
  go: code("Go", "go"),
  rs: code("Rust", "rust"),
  java: code("Java", "java"),
  kt: code("Kotlin", "kotlin"),
  cs: code("C#", "csharp"),
  fs: code("F#", "fsharp"),
  vb: code("Visual Basic", "vb"),
  c: code("C", "c"),
  h: code("C header", "c"),
  cpp: code("C++", "cpp"),
  cc: code("C++", "cpp"),
  hpp: code("C++ header", "cpp"),
  php: code("PHP", "php"),
  lua: code("Lua", "lua"),
  pl: code("Perl", "perl"),
  swift: code("Swift", "swift"),
  dart: code("Dart", "dart"),
  scala: code("Scala", "scala"),
  sql: code("SQL", "sql"),
  html: code("HTML", "html"),
  htm: code("HTML", "html"),
  css: code("CSS", "css"),
  scss: code("SCSS", "scss"),
  less: code("Less", "less"),
  vue: code("Vue", "vue"),
  svelte: code("Svelte", "svelte"),
  graphql: code("GraphQL", "graphql"),
  proto: code("Protocol Buffers", "proto"),
  csproj: code("C# project", "xml"),
  // Scripts
  sh: { label: "Shell script", icon: FileTerminal, tone: "exec", preview: "text", lang: "shellscript" },
  bash: { label: "Bash script", icon: FileTerminal, tone: "exec", preview: "text", lang: "shellscript" },
  zsh: { label: "Zsh script", icon: FileTerminal, tone: "exec", preview: "text", lang: "shellscript" },
  ps1: { label: "PowerShell script", icon: FileTerminal, tone: "exec", preview: "text", lang: "powershell" },
  bat: { label: "Batch script", icon: FileTerminal, tone: "exec", preview: "text", lang: "bat" },
  cmd: { label: "Batch script", icon: FileTerminal, tone: "exec", preview: "text", lang: "bat" },
  // Data and config
  json: data("JSON", "json", FileJson),
  jsonc: data("JSON with comments", "jsonc", FileJson),
  json5: data("JSON5", "json5", FileJson),
  yaml: data("YAML", "yaml"),
  yml: data("YAML", "yaml"),
  toml: data("TOML", "toml"),
  ini: data("INI", "ini"),
  cfg: data("Config", "ini"),
  conf: data("Config", "ini"),
  config: data("Config", "xml"),
  env: data("Environment", "dotenv"),
  properties: data("Properties", "properties"),
  xml: data("XML", "xml"),
  xsd: data("XML schema", "xml"),
  plist: data("Property list", "xml"),
  csv: { label: "CSV", icon: FileSpreadsheet, tone: "data", preview: "text", lang: "csv" },
  tsv: { label: "TSV", icon: FileSpreadsheet, tone: "data", preview: "text", lang: "tsv" },
  // Documents
  md: { label: "Markdown", icon: FileText, tone: "doc", preview: "markdown", lang: "markdown" },
  markdown: { label: "Markdown", icon: FileText, tone: "doc", preview: "markdown", lang: "markdown" },
  txt: { label: "Text", icon: FileText, tone: "plain", preview: "text" },
  log: { label: "Log", icon: FileText, tone: "plain", preview: "text", lang: "log" },
  rst: { label: "reStructuredText", icon: FileText, tone: "doc", preview: "text", lang: "rst" },
  pdf: { label: "PDF", icon: FileType, tone: "doc", preview: "binary" },
  // Secrets and certificates
  pem: { label: "PEM certificate or key", icon: FileKey, tone: "secret", preview: "text" },
  crt: { label: "Certificate", icon: FileBadge, tone: "secret", preview: "text" },
  cer: { label: "Certificate", icon: FileBadge, tone: "secret", preview: "text" },
  key: { label: "Private key", icon: FileKey, tone: "secret", preview: "text" },
  pfx: { label: "Certificate bundle", icon: FileLock, tone: "secret", preview: "binary" },
  p12: { label: "Certificate bundle", icon: FileLock, tone: "secret", preview: "binary" },
  // Images
  png: image("PNG image", "image/png"),
  jpg: image("JPEG image", "image/jpeg"),
  jpeg: image("JPEG image", "image/jpeg"),
  gif: image("GIF image", "image/gif"),
  webp: image("WebP image", "image/webp"),
  avif: image("AVIF image", "image/avif"),
  bmp: image("Bitmap image", "image/bmp"),
  ico: image("Icon", "image/x-icon"),
  svg: { label: "SVG image", icon: FileImage, tone: "media", preview: "svg", lang: "xml", mime: "image/svg+xml" },
  // Audio and video
  mp3: audio("MP3 audio", "audio/mpeg"),
  wav: audio("WAV audio", "audio/wav"),
  ogg: audio("Ogg audio", "audio/ogg"),
  flac: audio("FLAC audio", "audio/flac"),
  m4a: audio("M4A audio", "audio/mp4"),
  mp4: video("MP4 video", "video/mp4"),
  webm: video("WebM video", "video/webm"),
  mov: video("QuickTime video", "video/quicktime"),
  // Archives and binaries
  zip: archive("Zip archive"),
  tar: archive("Tar archive"),
  gz: archive("Gzip archive"),
  tgz: archive("Gzip tar archive"),
  bz2: archive("Bzip2 archive"),
  xz: archive("XZ archive"),
  zst: archive("Zstandard archive"),
  "7z": archive("7-Zip archive"),
  rar: archive("RAR archive"),
  jar: archive("Java archive"),
  war: archive("Web archive"),
  whl: archive("Python wheel"),
  deb: archive("Debian package"),
  rpm: archive("RPM package"),
  apk: archive("Alpine package"),
  so: { label: "Shared library", icon: File, tone: "plain", preview: "binary" },
  dll: { label: "Library", icon: File, tone: "plain", preview: "binary" },
  exe: { label: "Program", icon: FileTerminal, tone: "exec", preview: "binary" },
  wasm: { label: "WebAssembly", icon: FileCode, tone: "code", preview: "binary" },
  db: { label: "Database", icon: FileSpreadsheet, tone: "data", preview: "binary" },
  sqlite: { label: "SQLite database", icon: FileSpreadsheet, tone: "data", preview: "binary" },
};

/** Well-known names that have no extension, or whose extension misleads. */
const byName: Record<string, FileType> = {
  dockerfile: code("Dockerfile", "docker"),
  containerfile: code("Containerfile", "docker"),
  makefile: code("Makefile", "make"),
  ".gitignore": data("Ignore rules", "ignore", FileText),
  ".dockerignore": data("Ignore rules", "ignore", FileText),
  ".env": data("Environment", "dotenv"),
  ".bashrc": { label: "Shell profile", icon: FileTerminal, tone: "exec", preview: "text", lang: "shellscript" },
  ".profile": { label: "Shell profile", icon: FileTerminal, tone: "exec", preview: "text", lang: "shellscript" },
  hosts: data("Hosts file", "ini", FileText),
  passwd: data("User accounts", "ini", FileText),
  group: data("Groups", "ini", FileText),
  shadow: { label: "Password hashes", icon: FileLock, tone: "secret", preview: "text" },
  "readme": { label: "Readme", icon: FileText, tone: "doc", preview: "text" },
  license: { label: "License", icon: FileText, tone: "doc", preview: "text" },
};

const folder: FileType = { label: "Folder", icon: Folder, tone: "folder", preview: "binary" };
const link: FileType = { label: "Link", icon: FileSymlink, tone: "plain", preview: "binary" };
const unknown: FileType = { label: "File", icon: File, tone: "plain", preview: "text" };

export function fileType(entry: Pick<FileEntry, "name" | "isDir" | "kind" | "mode">): FileType {
  if (entry.isDir) return folder;
  const lower = entry.name.toLowerCase();
  const named = byName[lower];
  if (named) return named;
  // Dockerfile.dev, api.dockerfile, Containerfile.prod.
  if (/(?:^(?:docker|container)file[._-])|(?:\.(?:docker|container)file$)/.test(lower)) return byName[lower.includes("container") ? "containerfile" : "dockerfile"];
  const dot = lower.lastIndexOf(".");
  const ext = dot > 0 ? lower.slice(dot + 1) : "";
  if (ext && byExtension[ext]) return byExtension[ext];
  // Compound names: app.config.json, nginx.conf.template.
  for (const part of lower.split(".").slice(1).reverse()) if (byExtension[part]) return byExtension[part];
  if (entry.kind === "link") return link;
  // No extension but executable: a program or a script.
  if (/^-..x|^-.....x|^-........x/.test(entry.mode)) return { label: "Executable", icon: FileTerminal, tone: "exec", preview: "text" };
  return unknown;
}

/** How much to read for each preview: enough to be useful, never enough to stall the app. */
export function previewLimit(mode: PreviewMode) {
  return mode === "image" || mode === "svg" ? 16 << 20 : mode === "audio" || mode === "video" ? 32 << 20 : mode === "binary" ? 16 << 10 : 2 << 20;
}

/** Text is binary if it has NUL bytes or isn't valid UTF-8 near the start. */
export function looksBinary(bytes: Uint8Array) {
  const sample = bytes.subarray(0, 8192);
  if (sample.includes(0)) return true;
  try {
    // A multi-byte character cut by the sample boundary isn't evidence of binary, so trim it.
    let end = sample.length;
    while (end > 0 && end > sample.length - 4 && (sample[end - 1] & 0xc0) === 0x80) end--;
    if (end > 0 && sample[end - 1] >= 0xc0) end--;
    new TextDecoder("utf-8", { fatal: true }).decode(sample.subarray(0, end));
    return false;
  } catch {
    return true;
  }
}

/** Plain-language access for a Unix mode string like `-rw-r--r--`, plus a per-audience breakdown for tooltips. */
export function describeAccess(mode: string, isDir: boolean): { label: string; rows: { who: string; can: string }[] } {
  if (!/^[-a-zA-Z][-rwxsStT]{9}/.test(mode)) return { label: mode || "Unknown", rows: [] };
  if (mode[0] === "l") return { label: "Link", rows: [] };
  const has = (i: number) => mode[i] !== "-" && mode[i] !== "S" && mode[i] !== "T";
  const audience = (r: number) => ({ read: has(r), write: has(r + 1), exec: has(r + 2) });
  const [owner, group, others] = [audience(1), audience(4), audience(7)];
  const can = (a: ReturnType<typeof audience>) => {
    const words = isDir
      ? [a.read && "see contents", a.write && "add and remove", a.exec && "open"]
      : [a.read && "read", a.write && "edit", a.exec && "run"];
    const list = words.filter(Boolean) as string[];
    return list.length ? list.join(", ").replace(/^./, (c) => c.toUpperCase()) : "No access";
  };
  const rows = [
    { who: "Owner", can: can(owner) },
    { who: "Group", can: can(group) },
    { who: "Everyone else", can: can(others) },
  ];
  const sticky = isDir && /[tT]$/.test(mode.slice(0, 10));
  const anyRead = owner.read || group.read || others.read;
  const anyWrite = owner.write || group.write || others.write;
  let label: string;
  if (!anyRead && !anyWrite) label = "No access";
  else if (others.write) label = sticky ? "Anyone can add files" : "Anyone can edit";
  else if (group.write) label = "Group can edit";
  else if (!group.read && !others.read) label = "Owner only";
  else if (!anyWrite) label = "Read-only";
  else label = "Others can read";
  if (!isDir && (owner.exec || group.exec || others.exec)) label = `Runnable · ${label.replace(/^./, (c) => c.toLowerCase())}`;
  return { label, rows };
}
