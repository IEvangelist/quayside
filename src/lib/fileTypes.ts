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
import { t } from "./i18n";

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

/** A name, or a function that gives the label in the window's language when it's read. */
type Label = string | (() => string);
const read = (label: Label) => (typeof label === "string" ? label : label());

const code = (label: Label, lang: string): FileType => ({ get label() { return read(label); }, icon: FileCode, tone: "code", preview: "text", lang });
const data = (label: Label, lang: string, icon: LucideIcon = FileCog): FileType => ({ get label() { return read(label); }, icon, tone: "data", preview: "text", lang });
const image = (label: Label, mime: string): FileType => ({ get label() { return read(label); }, icon: FileImage, tone: "media", preview: "image", mime });
const audio = (label: Label, mime: string): FileType => ({ get label() { return read(label); }, icon: FileAudio, tone: "media", preview: "audio", mime });
const video = (label: Label, mime: string): FileType => ({ get label() { return read(label); }, icon: FileVideo, tone: "media", preview: "video", mime });
const archive = (label: Label): FileType => ({ get label() { return read(label); }, icon: FileArchive, tone: "archive", preview: "binary" });

const byExtension: Record<string, FileType> = {
  // Code
  // i18n-ignore-start: language names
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
  h: code(() => t("fileTypes.kind.header", "{{language}} header", { language: "C" }), "c"),
  cpp: code("C++", "cpp"),
  cc: code("C++", "cpp"),
  hpp: code(() => t("fileTypes.kind.header", "{{language}} header", { language: "C++" }), "cpp"),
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
  // i18n-ignore-end
  csproj: code(() => t("fileTypes.kind.project", "{{language}} project", { language: "C#" }), "xml"),
  // Scripts
  sh: { get label() { return t("fileTypes.kind.shellScript", "Shell script"); }, icon: FileTerminal, tone: "exec", preview: "text", lang: "shellscript" },
  // i18n-ignore-start: shell names
  bash: { get label() { return t("fileTypes.kind.script", "{{shell}} script", { shell: "Bash" }); }, icon: FileTerminal, tone: "exec", preview: "text", lang: "shellscript" },
  zsh: { get label() { return t("fileTypes.kind.script", "{{shell}} script", { shell: "Zsh" }); }, icon: FileTerminal, tone: "exec", preview: "text", lang: "shellscript" },
  ps1: { get label() { return t("fileTypes.kind.script", "{{shell}} script", { shell: "PowerShell" }); }, icon: FileTerminal, tone: "exec", preview: "text", lang: "powershell" },
  // i18n-ignore-end
  bat: { get label() { return t("fileTypes.kind.batchScript", "Batch script"); }, icon: FileTerminal, tone: "exec", preview: "text", lang: "bat" },
  cmd: { get label() { return t("fileTypes.kind.batchScript", "Batch script"); }, icon: FileTerminal, tone: "exec", preview: "text", lang: "bat" },
  // Data and config
  json: data("JSON", "json", FileJson),
  jsonc: data(() => t("fileTypes.kind.withComments", "{{format}} with comments", { format: "JSON" }), "jsonc", FileJson),
  json5: data("JSON5", "json5", FileJson),
  yaml: data("YAML", "yaml"),
  yml: data("YAML", "yaml"),
  toml: data("TOML", "toml"),
  ini: data("INI", "ini"),
  cfg: data(() => t("fileTypes.kind.config", "Config"), "ini"),
  conf: data(() => t("fileTypes.kind.config", "Config"), "ini"),
  config: data(() => t("fileTypes.kind.config", "Config"), "xml"),
  env: data(() => t("fileTypes.kind.environment", "Environment"), "dotenv"),
  properties: data(() => t("fileTypes.kind.properties", "Properties"), "properties"),
  xml: data("XML", "xml"),
  xsd: data(() => t("fileTypes.kind.schema", "{{format}} schema", { format: "XML" }), "xml"),
  plist: data(() => t("fileTypes.kind.propertyList", "Property list"), "xml"),
  csv: { label: "CSV", icon: FileSpreadsheet, tone: "data", preview: "text", lang: "csv" },
  tsv: { label: "TSV", icon: FileSpreadsheet, tone: "data", preview: "text", lang: "tsv" },
  // Documents
  // i18n-ignore-start: format names
  md: { label: "Markdown", icon: FileText, tone: "doc", preview: "markdown", lang: "markdown" },
  markdown: { label: "Markdown", icon: FileText, tone: "doc", preview: "markdown", lang: "markdown" },
  // i18n-ignore-end
  txt: { get label() { return t("fileTypes.kind.text", "Text"); }, icon: FileText, tone: "plain", preview: "text" },
  log: { get label() { return t("fileTypes.kind.log", "Log"); }, icon: FileText, tone: "plain", preview: "text", lang: "log" },
  rst: { label: "reStructuredText", icon: FileText, tone: "doc", preview: "text", lang: "rst" },
  pdf: { label: "PDF", icon: FileType, tone: "doc", preview: "binary" },
  // Secrets and certificates
  pem: { get label() { return t("fileTypes.kind.certificateOrKey", "{{format}} certificate or key", { format: "PEM" }); }, icon: FileKey, tone: "secret", preview: "text" },
  crt: { get label() { return t("fileTypes.kind.certificate", "Certificate"); }, icon: FileBadge, tone: "secret", preview: "text" },
  cer: { get label() { return t("fileTypes.kind.certificate", "Certificate"); }, icon: FileBadge, tone: "secret", preview: "text" },
  key: { get label() { return t("fileTypes.kind.privateKey", "Private key"); }, icon: FileKey, tone: "secret", preview: "text" },
  pfx: { get label() { return t("fileTypes.kind.certificateBundle", "Certificate bundle"); }, icon: FileLock, tone: "secret", preview: "binary" },
  p12: { get label() { return t("fileTypes.kind.certificateBundle", "Certificate bundle"); }, icon: FileLock, tone: "secret", preview: "binary" },
  // Images
  png: image(() => t("fileTypes.kind.image", "{{format}} image", { format: "PNG" }), "image/png"),
  jpg: image(() => t("fileTypes.kind.image", "{{format}} image", { format: "JPEG" }), "image/jpeg"),
  jpeg: image(() => t("fileTypes.kind.image", "{{format}} image", { format: "JPEG" }), "image/jpeg"),
  gif: image(() => t("fileTypes.kind.image", "{{format}} image", { format: "GIF" }), "image/gif"),
  webp: image(() => t("fileTypes.kind.image", "{{format}} image", { format: "WebP" }), "image/webp"),
  avif: image(() => t("fileTypes.kind.image", "{{format}} image", { format: "AVIF" }), "image/avif"),
  bmp: image(() => t("fileTypes.kind.bitmap", "Bitmap image"), "image/bmp"),
  ico: image(() => t("fileTypes.kind.icon", "Icon"), "image/x-icon"),
  svg: { get label() { return t("fileTypes.kind.image", "{{format}} image", { format: "SVG" }); }, icon: FileImage, tone: "media", preview: "svg", lang: "xml", mime: "image/svg+xml" },
  // Audio and video
  mp3: audio(() => t("fileTypes.kind.audio", "{{format}} audio", { format: "MP3" }), "audio/mpeg"),
  wav: audio(() => t("fileTypes.kind.audio", "{{format}} audio", { format: "WAV" }), "audio/wav"),
  // i18n-ignore: a format name
  ogg: audio(() => t("fileTypes.kind.audio", "{{format}} audio", { format: "Ogg" }), "audio/ogg"),
  flac: audio(() => t("fileTypes.kind.audio", "{{format}} audio", { format: "FLAC" }), "audio/flac"),
  m4a: audio(() => t("fileTypes.kind.audio", "{{format}} audio", { format: "M4A" }), "audio/mp4"),
  mp4: video(() => t("fileTypes.kind.video", "{{format}} video", { format: "MP4" }), "video/mp4"),
  webm: video(() => t("fileTypes.kind.video", "{{format}} video", { format: "WebM" }), "video/webm"),
  mov: video(() => t("fileTypes.kind.video", "{{format}} video", { format: "QuickTime" }), "video/quicktime"),
  // Archives and binaries
  // i18n-ignore-start: format and distribution names
  zip: archive(() => t("fileTypes.kind.archive", "{{format}} archive", { format: "Zip" })),
  tar: archive(() => t("fileTypes.kind.archive", "{{format}} archive", { format: "Tar" })),
  gz: archive(() => t("fileTypes.kind.archive", "{{format}} archive", { format: "Gzip" })),
  tgz: archive(() => t("fileTypes.kind.archive", "{{format}} archive", { format: "Gzip tar" })),
  bz2: archive(() => t("fileTypes.kind.archive", "{{format}} archive", { format: "Bzip2" })),
  xz: archive(() => t("fileTypes.kind.archive", "{{format}} archive", { format: "XZ" })),
  zst: archive(() => t("fileTypes.kind.archive", "{{format}} archive", { format: "Zstandard" })),
  "7z": archive(() => t("fileTypes.kind.archive", "{{format}} archive", { format: "7-Zip" })),
  rar: archive(() => t("fileTypes.kind.archive", "{{format}} archive", { format: "RAR" })),
  jar: archive(() => t("fileTypes.kind.archive", "{{format}} archive", { format: "Java" })),
  war: archive(() => t("fileTypes.kind.webArchive", "Web archive")),
  whl: archive("Python wheel"),
  deb: archive(() => t("fileTypes.kind.package", "{{format}} package", { format: "Debian" })),
  rpm: archive(() => t("fileTypes.kind.package", "{{format}} package", { format: "RPM" })),
  apk: archive(() => t("fileTypes.kind.package", "{{format}} package", { format: "Alpine" })),
  // i18n-ignore-end
  so: { get label() { return t("fileTypes.kind.sharedLibrary", "Shared library"); }, icon: File, tone: "plain", preview: "binary" },
  dll: { get label() { return t("fileTypes.kind.library", "Library"); }, icon: File, tone: "plain", preview: "binary" },
  exe: { get label() { return t("fileTypes.kind.program", "Program"); }, icon: FileTerminal, tone: "exec", preview: "binary" },
  wasm: { label: "WebAssembly", icon: FileCode, tone: "code", preview: "binary" },
  db: { get label() { return t("fileTypes.kind.database", "Database"); }, icon: FileSpreadsheet, tone: "data", preview: "binary" },
  sqlite: { get label() { return t("fileTypes.kind.productDatabase", "{{product}} database", { product: "SQLite" }); }, icon: FileSpreadsheet, tone: "data", preview: "binary" },
};

/** Well-known names that have no extension, or whose extension misleads. */
const byName: Record<string, FileType> = {
  // i18n-ignore-start: file names
  dockerfile: code("Dockerfile", "docker"),
  containerfile: code("Containerfile", "docker"),
  makefile: code("Makefile", "make"),
  // i18n-ignore-end
  ".gitignore": data(() => t("fileTypes.kind.ignoreRules", "Ignore rules"), "ignore", FileText),
  ".dockerignore": data(() => t("fileTypes.kind.ignoreRules", "Ignore rules"), "ignore", FileText),
  ".env": data(() => t("fileTypes.kind.environment", "Environment"), "dotenv"),
  ".bashrc": { get label() { return t("fileTypes.kind.shellProfile", "Shell profile"); }, icon: FileTerminal, tone: "exec", preview: "text", lang: "shellscript" },
  ".profile": { get label() { return t("fileTypes.kind.shellProfile", "Shell profile"); }, icon: FileTerminal, tone: "exec", preview: "text", lang: "shellscript" },
  hosts: data(() => t("fileTypes.kind.hosts", "Hosts file"), "ini", FileText),
  passwd: data(() => t("fileTypes.kind.userAccounts", "User accounts"), "ini", FileText),
  group: data(() => t("fileTypes.kind.groups", "Groups"), "ini", FileText),
  shadow: { get label() { return t("fileTypes.kind.passwordHashes", "Password hashes"); }, icon: FileLock, tone: "secret", preview: "text" },
  "readme": { get label() { return t("fileTypes.kind.readme", "Readme"); }, icon: FileText, tone: "doc", preview: "text" },
  license: { get label() { return t("fileTypes.kind.license", "License"); }, icon: FileText, tone: "doc", preview: "text" },
};

const folder: FileType = { get label() { return t("fileTypes.kind.folder", "Folder"); }, icon: Folder, tone: "folder", preview: "binary" };
const link: FileType = { get label() { return t("fileTypes.kind.link", "Link"); }, icon: FileSymlink, tone: "plain", preview: "binary" };
const unknown: FileType = { get label() { return t("fileTypes.kind.file", "File"); }, icon: File, tone: "plain", preview: "text" };

export function fileType(entry: Pick<FileEntry, "name" | "isDir" | "kind" | "mode">): FileType {
  if (entry.isDir) return folder;
  const lower = entry.name.toLowerCase();
  const named = byName[lower];
  if (named) return named;
  // Dockerfile.dev, api.dockerfile, Containerfile.prod.
  const buildFile = /^(dockerfile|containerfile)[._-]/.exec(lower) ?? /\.(dockerfile|containerfile)$/.exec(lower);
  if (buildFile) return byName[buildFile[1]];
  const dot = lower.lastIndexOf(".");
  const ext = dot > 0 ? lower.slice(dot + 1) : "";
  if (ext && byExtension[ext]) return byExtension[ext];
  // Compound names: app.config.json, nginx.conf.template.
  for (const part of lower.split(".").slice(1).reverse()) if (byExtension[part]) return byExtension[part];
  if (entry.kind === "link") return link;
  // No extension but executable: a program or a script.
  if (/^-..x|^-.....x|^-........x/.test(entry.mode)) return { label: t("fileTypes.kind.executable", "Executable"), icon: FileTerminal, tone: "exec", preview: "text" };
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
  if (!/^[-a-zA-Z][-rwxsStT]{9}/.test(mode)) return { label: mode || t("fileTypes.access.unknown", "Unknown"), rows: [] };
  if (mode[0] === "l") return { label: t("fileTypes.access.link", "Link"), rows: [] };
  const has = (i: number) => mode[i] !== "-" && mode[i] !== "S" && mode[i] !== "T";
  const audience = (r: number) => ({ read: has(r), write: has(r + 1), exec: has(r + 2) });
  const [owner, group, others] = [audience(1), audience(4), audience(7)];
  const can = (a: ReturnType<typeof audience>) => {
    // "rwx", "rx" and so on: the letters of what it may do, "" when nothing.
    const select = `${a.read ? "r" : ""}${a.write ? "w" : ""}${a.exec ? "x" : ""}`;
    return isDir
      ? t(
          "fileTypes.access.folder",
          { rwx: "See contents, add and remove, open", rw: "See contents, add and remove", rx: "See contents, open", r: "See contents", wx: "Add and remove, open", w: "Add and remove", x: "Open", other: "No access" },
          { select },
        )
      : t("fileTypes.access.file", { rwx: "Read, edit, run", rw: "Read, edit", rx: "Read, run", r: "Read", wx: "Edit, run", w: "Edit", x: "Run", other: "No access" }, { select });
  };
  const rows = [
    { who: t("fileTypes.access.owner", "Owner"), can: can(owner) },
    { who: t("fileTypes.access.group", "Group"), can: can(group) },
    { who: t("fileTypes.access.everyoneElse", "Everyone else"), can: can(others) },
  ];
  const sticky = isDir && /[tT]$/.test(mode.slice(0, 10));
  const anyRead = owner.read || group.read || others.read;
  const anyWrite = owner.write || group.write || others.write;
  let access: string;
  if (!anyRead && !anyWrite) access = "none";
  else if (others.write) access = sticky ? "anyoneAdds" : "anyoneEdits";
  else if (group.write) access = "groupEdits";
  else if (!group.read && !others.read) access = "ownerOnly";
  else if (!anyWrite) access = "readOnly";
  else access = "othersRead";
  // Only a folder is sticky, so a runnable file is never "anyone can add files".
  const label =
    !isDir && (owner.exec || group.exec || others.exec)
      ? t(
          "fileTypes.access.runnable",
          { none: "Runnable · no access", anyoneEdits: "Runnable · anyone can edit", groupEdits: "Runnable · group can edit", ownerOnly: "Runnable · owner only", readOnly: "Runnable · read-only", other: "Runnable · others can read" },
          { select: access },
        )
      : t(
          "fileTypes.access.summary",
          { none: "No access", anyoneAdds: "Anyone can add files", anyoneEdits: "Anyone can edit", groupEdits: "Group can edit", ownerOnly: "Owner only", readOnly: "Read-only", other: "Others can read" },
          { select: access },
        );
  return { label, rows };
}
