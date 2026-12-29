// Installs, starts, upgrades and removes Quayside with one of its installers, the way people do, on a
// clean GitHub runner (.github/workflows/install.yml; docs/releasing.md, "Install checks").
//
//   node e2e/install.mjs plan
//   node e2e/install.mjs check --kind nsis --from v0.11.1 --to v0.11.2
//   node e2e/install.mjs check --kind deb --from v0.11.2 --to installers --to-version 0.11.3
//
// `plan` picks the release to upgrade from and the version a branch build gets (env TAG and FROM)
// and writes them to $GITHUB_OUTPUT. `check` takes one installer for this machine's processor:
// --kind nsis or msi on Windows, deb or appimage on Ubuntu, rpm on Fedora, dmg on macOS. --from is
// a published release; --to is another release or a folder of freshly built installers.
//
// 1. Installs --from, turns on its MCP server as a user would, starts it, and asks the running app
//    which version it is through `quayside mcp`. It has to answer and keep running.
// 2. Installs --to over it the way Quayside's updater runs installers, starts it again, and checks
//    the new version is the one running and kept every file the old one wrote. Releases up to
//    0.11.2 kept them in the app's config folder, and later ones move them to ~/.quayside.
//    `quayside --version` has to work from a new terminal where the installer puts quayside on the
//    PATH (the setup.exe adds its bin folder to the user PATH once; the .deb and .rpm install
//    /usr/bin/quayside), and from where it's installed otherwise, and `quayside status --json` has
//    to answer while the app runs.
// 3. Uninstalls it and checks the app, its shortcuts and its registrations went with it, and that
//    the user PATH is as it was before the first install. What's left
//    has to be what the Uninstall section of website/content/docs/install.md says stays: its
//    command for this OS runs next, and afterwards nothing of Quayside's may remain.
// 4. Installs --to on the now clean machine, checks the command line again, starts it, and removes
//    it again.
//
// Each step is timed, and starting has a budget. The results go to the job summary, and the app's
// output, its own logs and the installers' logs to --logs (default install-check/logs).
//
// It deletes Quayside's settings and data, so outside GitHub Actions it only runs with --on-this-machine.
import { spawn, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { appendFileSync, chmodSync, closeSync, copyFileSync, cpSync, createWriteStream, existsSync, lstatSync, mkdirSync, mkdtempSync, openSync, readdirSync, readFileSync, realpathSync, rmSync, statSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { basename, dirname, join, resolve, sep } from "node:path";
import { performance } from "node:perf_hooks";
import { Readable } from "node:stream";
import { pipeline } from "node:stream/promises";
import { fileURLToPath, pathToFileURL } from "node:url";
import { compareVersions, previousVersion } from "../scripts/release-notes.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const conf = JSON.parse(readFileSync(join(root, "src-tauri", "tauri.conf.json"), "utf8"));
const PRODUCT = conf.productName;
const IDENTIFIER = conf.identifier;
const PUBLISHER = conf.bundle.publisher;
const SCHEMES = conf.plugins?.["deep-link"]?.desktop?.schemes ?? [];
const BINARY = /^\[package\][^[]*?^name\s*=\s*"([^"]+)"/m.exec(readFileSync(join(root, "src-tauri", "Cargo.toml"), "utf8"))[1];
const INSTALL_DOC = join(root, "website", "content", "docs", "install.md");
const repo = process.env.GITHUB_REPOSITORY || "IEvangelist/quayside";

// Seconds. Starting is from launch until the MCP server answers; the budget fails the step, the
// timeout only decides how long to wait before calling it hung.
const STARTUP_BUDGET = 30;
const STARTUP_TIMEOUT = 120;
const HOLD = 15;

// --- Versions and releases ------------------------------------------------------------------------

const VERSION = /^v?(\d+)\.(\d+)\.(\d+)(?:-[0-9A-Za-z.-]+)?$/;

/** The newest Stable release among `versions`, which is what a build from a branch upgrades from. */
export function newestStable(versions) {
  return versions.filter((v) => VERSION.test(v) && !v.includes("-")).sort(compareVersions).at(-1) ?? null;
}

/**
 * The version a branch build gets: its own, or the patch after the release it upgrades from when
 * that's already out. Between releases main still carries the last release's version, and an
 * installer can't upgrade a copy to the version it already has.
 */
export function buildVersion(branch, from) {
  if (compareVersions(branch, from) > 0) return String(branch).replace(/^v/, "");
  const [, major, minor, patch] = VERSION.exec(from).map(Number);
  return `${major}.${minor}.${patch + 1}`;
}

/** The version in an installer's file name, such as Quayside_0.11.2_x64-setup.exe or Quayside-0.11.2-1.x86_64.rpm. */
export function versionInName(name) {
  const m = /^[^-]+-(.+)-\d+\.\w+\.rpm$/.exec(name) ?? /^[^_]+_([^_]+)_/.exec(name);
  if (!m || !VERSION.test(m[1])) throw new Error(`Can't read a version from ${name}`);
  return m[1];
}

// --- Installers -----------------------------------------------------------------------------------

const ARCH_NAMES = {
  x64: { nsis: "x64", msi: "x64", deb: "amd64", rpm: "x86_64", appimage: "amd64", dmg: "x64" },
  arm64: { nsis: "arm64", msi: "arm64", deb: "arm64", rpm: "aarch64", appimage: "aarch64", dmg: "aarch64" },
};

export const KINDS = {
  nsis: { os: "win32", title: "setup.exe, for one account", file: (a) => new RegExp(`_${a}-setup\\.exe$`) },
  msi: { os: "win32", title: "MSI, for every account", file: (a) => new RegExp(`_${a}_en-US\\.msi$`) },
  deb: { os: "linux", title: ".deb", file: (a) => new RegExp(`_${a}\\.deb$`) },
  rpm: { os: "linux", title: ".rpm", file: (a) => new RegExp(`\\.${a}\\.rpm$`) },
  appimage: { os: "linux", title: "AppImage", file: (a) => new RegExp(`_${a}\\.AppImage$`) },
  dmg: { os: "darwin", title: "DMG", file: (a) => new RegExp(`_${a}\\.dmg$`) },
};

/** The file name pattern of `kind`'s installer for `arch` (Node's process.arch). */
export function installerPattern(kind, arch) {
  const names = ARCH_NAMES[arch];
  if (!names || !KINDS[kind]) throw new Error(`No ${kind} installer for ${arch} processors`);
  return KINDS[kind].file(names[kind]);
}

// --- install.md -------------------------------------------------------------------------------------

const DOC_OS = { Windows: "win32", macOS: "darwin", Linux: "linux" };

/**
 * The commands the Uninstall section of install.md gives for removing what Quayside leaves on each
 * OS: the code block right after a line that starts "On Windows", "On macOS" or "On Linux", and
 * the one after a line that starts "For the AppImage", which the AppImage needs as well.
 */
export function removalCommands(markdown) {
  const lines = markdown.split(/\r?\n/);
  const start = lines.findIndex((l) => /^## Uninstall\s*$/.test(l));
  if (start < 0) throw new Error('install.md has no "## Uninstall" section');
  const found = {};
  let lead = "";
  for (let i = start + 1; i < lines.length && !/^## /.test(lines[i]); i++) {
    const fence = /^```(\w*)\s*$/.exec(lines[i]);
    if (!fence) {
      if (lines[i].trim()) lead = lines[i].trim();
      continue;
    }
    const body = [];
    for (i++; i < lines.length && !/^```\s*$/.test(lines[i]); i++) body.push(lines[i]);
    const os = /^On (Windows|macOS|Linux)\b/.exec(lead)?.[1];
    const block = { lang: fence[1], code: body.join("\n") };
    if (os) found[DOC_OS[os]] = block;
    else if (/^For the AppImage\b/.test(lead)) found.appimage = block;
    lead = "";
  }
  return found;
}

// --- Files ------------------------------------------------------------------------------------------

/** Everything under `roots` (each to `depth` levels) whose name matches `pattern`, without descending into matches or `skip`. */
export function findNamed(roots, pattern, skip = []) {
  const found = new Set();
  const skipped = (path) => skip.some((s) => s && (path === s || path.startsWith(s + sep)));
  const visit = (dir, depth) => {
    let entries;
    try {
      entries = readdirSync(dir, { withFileTypes: true });
    } catch {
      return;
    }
    for (const entry of entries) {
      const path = join(dir, entry.name);
      if (skipped(path)) continue;
      if (pattern.test(entry.name)) found.add(path);
      else if (depth > 1 && entry.isDirectory()) visit(path, depth - 1);
    }
  };
  for (const { dir, depth } of roots) if (dir) visit(dir, depth);
  return [...found].sort();
}

/** Files under `dir`, relative to it, with forward slashes. */
function filesUnder(dir) {
  const out = [];
  const visit = (d, prefix) => {
    let entries;
    try {
      entries = readdirSync(d, { withFileTypes: true });
    } catch {
      return;
    }
    for (const entry of entries) {
      const rel = prefix ? `${prefix}/${entry.name}` : entry.name;
      if (entry.isDirectory()) visit(join(d, entry.name), rel);
      else out.push(rel);
    }
  };
  visit(dir, "");
  return out.sort();
}

function sizeOf(path) {
  if (!existsSync(path)) return 0;
  const stat = lstatSync(path);
  if (!stat.isDirectory()) return stat.size;
  return filesUnder(path).reduce((sum, rel) => sum + lstatSync(join(path, rel)).size, 0);
}

const sha256 = (file) => createHash("sha256").update(readFileSync(file)).digest("hex");
const mb = (bytes) => `${(bytes / 1048576).toFixed(1)} MB`;
const seconds = (s) => `${s.toFixed(1)} s`;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const say = (message) => console.log(`install: ${message}`);

// --- Commands ---------------------------------------------------------------------------------------

let logs = resolve("install-check", "logs");

/** Runs a program to the end, logs its output and fails on an exit code outside `ok`. */
function exec(cmd, args, { ok = [0], timeout = 600_000, env, verbatim = false } = {}) {
  const started = performance.now();
  const r = spawnSync(cmd, args, { encoding: "utf8", timeout, env: env ?? process.env, windowsHide: true, windowsVerbatimArguments: verbatim, maxBuffer: 64 * 1048576 });
  const output = `${r.stdout ?? ""}${r.stderr ?? ""}`;
  appendFileSync(join(logs, "commands.log"), `$ ${cmd} ${args.join(" ")}\n${output}\n[exit ${r.status ?? r.signal ?? r.error?.message} after ${seconds((performance.now() - started) / 1000)}]\n\n`);
  if (r.error) throw new Error(`${basename(cmd)} didn't run: ${r.error.message}`);
  if (!ok.includes(r.status)) {
    const tail = output.trim().split(/\r?\n/).slice(-15).join("\n");
    throw new Error(`${basename(cmd)} ${args.join(" ")} exited with ${r.status ?? r.signal}${tail ? `:\n${tail}` : ""}`);
  }
  return r.stdout ?? "";
}

const isRoot = () => process.getuid?.() === 0;
const asRoot = (cmd, args, options) => (isRoot() ? exec(cmd, args, options) : exec("sudo", ["env", "DEBIAN_FRONTEND=noninteractive", cmd, ...args], options));

/** A PowerShell single-quoted string. */
const q = (s) => `'${String(s).replace(/'/g, "''")}'`;

let shell;
/**
 * Runs a query in PowerShell 7 where it's installed, and Windows PowerShell otherwise. Windows
 * PowerShell takes over 20 seconds to start on GitHub's Arm64 runner.
 */
function powershell(script) {
  shell ??= spawnSync("pwsh", ["-NoProfile", "-Command", "exit 0"], { windowsHide: true }).status === 0 ? "pwsh" : "powershell.exe";
  return exec(shell, ["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script], { timeout: 120_000 }).trim();
}

async function waitFor(test, ms, what) {
  const until = Date.now() + ms;
  for (;;) {
    if (await test()) return;
    if (Date.now() > until) throw new Error(`Gave up after ${ms / 1000} s waiting for ${what}`);
    await sleep(1000);
  }
}

// --- GitHub -----------------------------------------------------------------------------------------

async function github(path) {
  const headers = { accept: "application/vnd.github+json", "user-agent": "quayside-install-check", "x-github-api-version": "2022-11-28" };
  const token = process.env.GH_TOKEN || process.env.GITHUB_TOKEN;
  if (token) headers.authorization = `Bearer ${token}`;
  const res = await fetch(`https://api.github.com/${path}`, { headers, signal: AbortSignal.timeout(30_000) });
  if (!res.ok) throw new Error(`GitHub answered ${res.status} for ${path}`);
  return res.json();
}

/** Downloads the installer matching `pattern` from release `tag` into `dir`. */
async function download(tag, pattern, dir) {
  const release = await github(`repos/${repo}/releases/tags/${encodeURIComponent(tag)}`);
  const asset = release.assets.find((a) => pattern.test(a.name));
  if (!asset) throw new Error(`${tag} has no installer matching ${pattern}: ${release.assets.map((a) => a.name).join(", ")}`);
  mkdirSync(dir, { recursive: true });
  const file = join(dir, asset.name);
  for (let attempt = 1; ; attempt++) {
    try {
      const res = await fetch(asset.browser_download_url, { signal: AbortSignal.timeout(600_000) });
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      await pipeline(Readable.fromWeb(res.body), createWriteStream(file));
      if (statSync(file).size !== asset.size) throw new Error(`got ${statSync(file).size} of ${asset.size} bytes`);
      if (asset.digest?.startsWith("sha256:") && `sha256:${sha256(file)}` !== asset.digest) throw new Error("its SHA-256 doesn't match the release's");
      return file;
    } catch (e) {
      if (attempt === 3) throw new Error(`Couldn't download ${asset.name}: ${e.message}`);
      await sleep(5000 * attempt);
    }
  }
}

function findInstaller(dir, pattern) {
  const matches = filesUnder(dir).filter((rel) => pattern.test(basename(rel)));
  if (matches.length !== 1) throw new Error(`Expected one installer matching ${pattern} in ${dir}, found ${matches.length}: ${matches.join(", ") || "none"}`);
  return join(dir, matches[0]);
}

// --- Where Quayside keeps things --------------------------------------------------------------------

const home = homedir();
const env = process.env;
const DATA_DIR = join(home, ".quayside");
// Tauri's app config folder, which held the settings and data before .quayside did.
const CONFIG_DIR =
  process.platform === "win32"
    ? join(env.APPDATA ?? "", IDENTIFIER)
    : process.platform === "darwin"
      ? join(home, "Library", "Application Support", IDENTIFIER)
      : join(env.XDG_CONFIG_HOME || join(home, ".config"), IDENTIFIER);
const LOG_DIR =
  process.platform === "win32"
    ? join(env.LOCALAPPDATA ?? "", IDENTIFIER, "logs")
    : process.platform === "darwin"
      ? join(home, "Library", "Logs", IDENTIFIER)
      : join(env.XDG_DATA_HOME || join(home, ".local", "share"), IDENTIFIER, "logs");
// Where a Linux desktop keeps an account's own desktop files, and the link handler the deep-link
// plugin writes there for a copy that registers itself: the AppImage, and packages up to 0.11.2.
const APPLICATIONS = join(env.XDG_DATA_HOME || join(home, ".local", "share"), "applications");
const HANDLER = join(APPLICATIONS, `${BINARY}-handler.desktop`);

// Releases up to 0.11.2 kept their settings and data in the config folder. Later ones keep them in
// ~/.quayside, and their first launch moves everything there except what src-tauri/src/home.rs
// leaves: the window-state plugin's file and the Kubernetes cluster WSL registered by path.
const LAST_IN_CONFIG_DIR = "0.11.2";
const STAYS = [".window-state.json", "k3s"];

/** Whether `version` keeps its settings and data in the app's config folder rather than ~/.quayside. */
export function usesConfigDir(version) {
  return compareVersions(String(version).replace(/^v/, ""), LAST_IN_CONFIG_DIR) <= 0;
}

const dataDirOf = (version) => (usesConfigDir(version) ? CONFIG_DIR : DATA_DIR);

/** Every place Quayside, its installers or the system on its behalf could leave something named after it. */
function leftoverRoots() {
  if (process.platform === "win32") {
    const programs = (base) => base && join(base, "Microsoft", "Windows", "Start Menu", "Programs");
    return [
      { dir: home, depth: 1 },
      { dir: env.LOCALAPPDATA, depth: 1 },
      { dir: env.APPDATA, depth: 1 },
      { dir: programs(env.APPDATA), depth: 2 },
      { dir: programs(env.ProgramData), depth: 2 },
      { dir: join(home, "Desktop"), depth: 1 },
      { dir: env.PUBLIC && join(env.PUBLIC, "Desktop"), depth: 1 },
      { dir: env.ProgramFiles, depth: 1 },
      { dir: env["ProgramFiles(x86)"], depth: 1 },
      { dir: env.ProgramData, depth: 1 },
    ];
  }
  if (process.platform === "darwin") {
    return [
      { dir: home, depth: 1 },
      { dir: join(home, "Library"), depth: 2 },
      { dir: "/Applications", depth: 1 },
      { dir: join(home, "Applications"), depth: 1 },
    ];
  }
  return [
    { dir: home, depth: 1 },
    { dir: join(home, ".local", "share"), depth: 2 },
    { dir: join(home, ".config"), depth: 1 },
    { dir: join(home, ".cache"), depth: 1 },
    { dir: join(home, "Applications"), depth: 1 },
    { dir: "/usr/share/applications", depth: 1 },
    { dir: "/usr/bin", depth: 1 },
    { dir: "/usr/lib", depth: 1 },
    { dir: "/opt", depth: 1 },
  ];
}

const UNINSTALL_ROOTS = ["HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall", "HKLM:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall", "HKLM:\\Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall"];
// Sets $entries to the Apps list's entries named Quayside.
const ENTRIES = `$entries = @(foreach ($root in ${UNINSTALL_ROOTS.map(q).join(",")}) { if (Test-Path $root) { Get-ChildItem $root | ForEach-Object { $p = Get-ItemProperty $_.PSPath; if ($p.DisplayName -eq ${q(PRODUCT)}) { [pscustomobject]@{ key = $_.Name; version = [string]$p.DisplayVersion; location = [string]$p.InstallLocation; msi = [bool]$p.WindowsInstaller } } } } })`;

/** The Apps list's entries named Quayside. */
function uninstallEntries() {
  return JSON.parse(powershell(`${ENTRIES}; ConvertTo-Json -InputObject $entries -Compress`) || "[]") ?? [];
}

/** Registry keys and values Quayside's installers or the app itself write, the Apps list's entries among them. */
function registryLeftovers() {
  const keys = [
    ...SCHEMES.flatMap((s) => [`HKCU:\\Software\\Classes\\${s}`, `HKLM:\\Software\\Classes\\${s}`]),
    `HKCU:\\Software\\${PUBLISHER}\\${PRODUCT}`,
    `HKLM:\\Software\\${PUBLISHER}\\${PRODUCT}`,
    `HKLM:\\Software\\WOW6432Node\\${PUBLISHER}\\${PRODUCT}`,
  ];
  const json = powershell(
    `${ENTRIES}; $found = @(foreach ($k in ${keys.map(q).join(",")}) { if (Test-Path -LiteralPath $k) { $k } }); foreach ($run in 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Run', 'HKLM:\\Software\\Microsoft\\Windows\\CurrentVersion\\Run') { $v = Get-ItemProperty -LiteralPath $run -ErrorAction SilentlyContinue; if ($v -and $v.PSObject.Properties.Name -contains ${q(PRODUCT)}) { $found += "$run\\${PRODUCT}" } }; $found += @($entries | ForEach-Object { $_.key }); ConvertTo-Json -InputObject $found -Compress`,
  );
  return JSON.parse(json || "[]") ?? [];
}

function fileVersion(exe) {
  return powershell(`$i = (Get-Item -LiteralPath ${q(exe)}).VersionInfo; '{0}.{1}.{2}' -f $i.FileMajorPart, $i.FileMinorPart, $i.FileBuildPart`);
}

/** Shortcuts named after Quayside in the Start menu and on the desktop, for one account and for all. */
function windowsShortcuts() {
  const name = new RegExp(`^${PRODUCT}\\.lnk$`, "i");
  const roots = leftoverRoots().filter((r) => /Programs$|Desktop$/.test(r.dir ?? ""));
  return findNamed(roots, name);
}

const normalize = (version) => String(version).replace(/^v/, "").replace(/^(\d+\.\d+\.\d+)(?:\.0)?(?:-1)?$/, "$1");

// --- Each installer ---------------------------------------------------------------------------------

/**
 * How each kind installs, upgrades and uninstalls. `install` returns how it ran; `installed` what's
 * on disk: the version the installer recorded, the app's executable, and the files and shortcuts
 * that have to go again when it's removed.
 */
const installers = {
  nsis: {
    // A download installs silently here; an upgrade runs the way Quayside's updater runs it, with
    // the installMode from tauri.conf.json (passive) and /UPDATE.
    install(file, { upgrade }) {
      const args = upgrade ? ["/P", "/UPDATE"] : ["/S"];
      exec(file, args);
      return `\`${args.join(" ")}\``;
    },
    installed() {
      const entries = uninstallEntries();
      if (entries.length !== 1) throw new Error(`The Apps list has ${entries.length} entries named ${PRODUCT}: ${entries.map((e) => `${e.key} (${e.version})`).join(", ")}`);
      const [entry] = entries;
      if (!entry.key.startsWith("HKEY_CURRENT_USER\\")) throw new Error(`The setup.exe registered ${PRODUCT} for every account (${entry.key})`);
      const dir = entry.location.replace(/^"|"$/g, "") || join(env.LOCALAPPDATA, PRODUCT);
      const exe = join(dir, `${BINARY}.exe`);
      return { version: entry.version, fileVersion: fileVersion(exe), exe, dir, files: filesUnder(dir).map((f) => join(dir, f)), shortcuts: windowsShortcuts(), registry: [entry.key] };
    },
    async uninstall(info, { fresh }) {
      // A fresh copy goes with "Delete the application data" ticked, as /DELETEAPPDATA does silently.
      const args = fresh ? ["/S", "/DELETEAPPDATA"] : ["/S"];
      const uninstaller = join(info.dir, "uninstall.exe");
      exec(uninstaller, args);
      // The uninstaller copies itself to %TEMP% and returns at once; the copy does the work.
      await waitFor(() => !existsSync(uninstaller) && uninstallEntries().length === 0, 180_000, "the uninstaller to finish");
      return `\`uninstall.exe ${args.join(" ")}\``;
    },
  },
  msi: {
    // A first install as an administrator deploys it; an upgrade as Quayside's updater runs msiexec.
    install(file, { upgrade }) {
      const log = join(logs, `msiexec-${upgrade ? "upgrade" : "install"}-${Date.now()}.log`);
      const mode = upgrade ? "/passive" : "/qn";
      exec("msiexec.exe", ["/i", file, mode, "/norestart", "/l*v", log], { ok: [0, 1641, 3010] });
      return `\`msiexec /i ${mode}\``;
    },
    installed() {
      const entries = uninstallEntries();
      if (entries.length !== 1) throw new Error(`The Apps list has ${entries.length} entries named ${PRODUCT}: ${entries.map((e) => `${e.key} (${e.version})`).join(", ")}`);
      const [entry] = entries;
      if (!entry.msi || !entry.key.startsWith("HKEY_LOCAL_MACHINE\\")) throw new Error(`Expected a Windows Installer entry for every account, found ${entry.key}`);
      const dir = entry.location.replace(/^"|"$/g, "").replace(/\\$/, "") || join(env.ProgramFiles, PRODUCT);
      const exe = join(dir, `${BINARY}.exe`);
      return { version: entry.version, fileVersion: fileVersion(exe), exe, dir, files: filesUnder(dir).map((f) => join(dir, f)), shortcuts: windowsShortcuts(), registry: [entry.key], productCode: entry.key.split("\\").pop() };
    },
    async uninstall(info) {
      // As Settings > Apps does: msiexec /x with the product code from the Apps list.
      const log = join(logs, `msiexec-uninstall-${Date.now()}.log`);
      exec("msiexec.exe", ["/x", info.productCode, "/qn", "/norestart", "/l*v", log], { ok: [0, 1641, 3010] });
      return `\`msiexec /x ${info.productCode} /qn\``;
    },
  },
  deb: {
    install(file) {
      asRoot("apt-get", ["install", "-y", file]);
      return `\`apt-get install ./${basename(file)}\``;
    },
    installed(file) {
      const name = packageName("deb", file);
      const [status, version, size] = exec("dpkg-query", ["-W", "-f=${Status}\t${Version}\t${Installed-Size}", name]).split("\t");
      if (status !== "install ok installed") throw new Error(`dpkg says ${name} is "${status}"`);
      const files = exec("dpkg", ["-L", name]).split("\n").filter((f) => f && existsSync(f) && !statSync(f).isDirectory());
      return { version, exe: packagedExe(files), files, installedSize: Number(size) * 1024 };
    },
    uninstall(info, _, file) {
      const name = packageName("deb", file);
      asRoot("apt-get", ["remove", "-y", name]);
      return `\`apt-get remove ${name}\``;
    },
  },
  rpm: {
    install(file) {
      asRoot("dnf", ["install", "-y", file]);
      return `\`dnf install ./${basename(file)}\``;
    },
    installed(file) {
      const name = packageName("rpm", file);
      const [version, size] = exec("rpm", ["-q", "--qf", "%{VERSION}\t%{SIZE}", name]).split("\t");
      const files = exec("rpm", ["-ql", name]).split("\n").filter((f) => f && existsSync(f) && !statSync(f).isDirectory());
      return { version, exe: packagedExe(files), files, installedSize: Number(size) };
    },
    uninstall(info, _, file) {
      const name = packageName("rpm", file);
      asRoot("dnf", ["remove", "-y", name]);
      return `\`dnf remove ${name}\``;
    },
  },
  appimage: {
    // Kept in ~/Applications under one name; the AppImage's own updater replaces the file in place.
    path: join(home, "Applications", `${PRODUCT}.AppImage`),
    install(file, { upgrade }) {
      mkdirSync(dirname(this.path), { recursive: true });
      copyFileSync(file, this.path);
      chmodSync(this.path, 0o755);
      return upgrade ? "the new file in place of the old one" : "`chmod +x`";
    },
    installed() {
      if (!existsSync(this.path)) throw new Error(`${this.path} isn't there`);
      return { version: null, exe: this.path, files: [this.path], installedSize: statSync(this.path).size };
    },
    uninstall() {
      rmSync(this.path, { force: true });
      return "the AppImage deleted";
    },
  },
  dmg: {
    app: join("/Applications", `${PRODUCT}.app`),
    // Open the DMG and drag Quayside to Applications; replacing it is what an upgrade from a new
    // download is, and what the updater does to the app bundle.
    install(file, { upgrade }) {
      const mount = mkdtempSync(join(tmpdir(), "quayside-dmg-"));
      exec("hdiutil", ["attach", "-nobrowse", "-readonly", "-noautoopen", "-mountpoint", mount, file]);
      try {
        const app = readdirSync(mount).find((n) => n.endsWith(".app"));
        if (!app) throw new Error(`The DMG has no app: ${readdirSync(mount).join(", ")}`);
        if (upgrade) rmSync(this.app, { recursive: true, force: true });
        exec("ditto", [join(mount, app), this.app]);
      } finally {
        exec("hdiutil", ["detach", mount, "-force"], { ok: [0, 1] });
      }
      // What choosing Open Anyway does for an app that isn't notarized yet.
      exec("xattr", ["-cr", this.app]);
      return upgrade ? "the new app in place of the old one" : "copied to Applications";
    },
    installed() {
      const plist = join(this.app, "Contents", "Info.plist");
      if (!existsSync(plist)) throw new Error(`${this.app} isn't there`);
      const read = (key) => exec("/usr/libexec/PlistBuddy", ["-c", `Print :${key}`, plist]).trim();
      return { version: read("CFBundleShortVersionString"), exe: join(this.app, "Contents", "MacOS", read("CFBundleExecutable")), files: [this.app], installedSize: sizeOf(this.app) };
    },
    uninstall() {
      rmSync(this.app, { recursive: true, force: true });
      return "moved out of Applications";
    },
  },
};

const packageNames = {};
function packageName(kind, file) {
  packageNames[kind] ??= kind === "deb" ? exec("dpkg-deb", ["-f", file, "Package"]).trim() : exec("rpm", ["-qp", "--qf", "%{NAME}", file]).trim();
  return packageNames[kind];
}

function packagedExe(files) {
  const exe = files.find((f) => f === `/usr/bin/${BINARY}`) ?? files.find((f) => f.startsWith("/usr/bin/"));
  if (!exe) throw new Error(`The package installs no program in /usr/bin: ${files.join(", ")}`);
  return exe;
}

// --- The command line -------------------------------------------------------------------------------

// Releases up to 0.11.2 have no command line: `quayside status` would open a second window instead.
const LAST_WITHOUT_CLI = "0.11.2";

/** Whether `version` has the quayside command line, which its setup.exe puts on the PATH. */
export function hasCommandLine(version) {
  return compareVersions(String(version).replace(/^v/, ""), LAST_WITHOUT_CLI) > 0;
}

/** The user's PATH as the registry keeps it, with its variables unexpanded; "" when there's none. */
function userPath() {
  return JSON.parse(powershell(`ConvertTo-Json -Compress -InputObject ([string](Get-Item -LiteralPath 'HKCU:\\Environment').GetValue('Path', '', 'DoNotExpandEnvironmentNames'))`));
}

/** How many of a PATH's entries are `dir`, read as Windows reads them: variables expanded, in any case, with or without a trailing backslash. */
export function entriesFor(path, dir, vars = process.env) {
  const lookup = (name) => vars[Object.keys(vars).find((k) => k.toLowerCase() === name.toLowerCase())];
  const plain = (p) => p.replace(/%([^%;]+)%/g, (m, name) => lookup(name) ?? m).replace(/[\\/]+$/, "").toLowerCase();
  return path.split(";").filter((entry) => entry && plain(entry) === plain(dir)).length;
}

/** The environment of a terminal opened now: Windows builds its PATH from the machine's, then the user's. */
function newTerminalEnv() {
  const path = JSON.parse(powershell(`ConvertTo-Json -Compress -InputObject ((@([Environment]::GetEnvironmentVariable('Path', 'Machine'), [Environment]::GetEnvironmentVariable('Path', 'User')) | Where-Object { $_ }) -join ';')`));
  return { ...Object.fromEntries(Object.entries(process.env).filter(([k]) => k.toLowerCase() !== "path")), Path: path };
}

/**
 * Runs `quayside` the way someone would after installing `kind`: from a new terminal where the
 * installer puts it on the PATH (the setup.exe, .deb and .rpm), and otherwise from where it's
 * installed. Returns what it printed; `which` asks which program a new terminal finds instead.
 */
function quaysideFor(kind, info) {
  const cmd = env.ComSpec ?? "cmd.exe";
  const shim = info.dir && join(info.dir, "bin", "quayside.cmd");
  // What a terminal opened now gets, read once so the times below are quayside's own.
  const terminal = kind === "nsis" ? newTerminalEnv() : null;
  return (args, { ok = [0], which = false } = {}) => {
    const line = args.join(" ");
    if (kind === "nsis") return exec(cmd, ["/d", "/s", "/c", which ? `"where $Path:quayside"` : `"quayside ${line}"`], { env: terminal, verbatim: true, ok });
    if (kind === "msi") return exec(cmd, ["/d", "/s", "/c", `""${shim}" ${line}"`], { verbatim: true, ok });
    if (kind === "deb" || kind === "rpm") return exec("sh", ["-c", which ? "command -v quayside" : `quayside ${line}`], { ok });
    return exec(info.exe, args, { ok });
  };
}

// --- Starting Quayside ------------------------------------------------------------------------------

const appEnv = () => ({ ...process.env, RUST_BACKTRACE: "1" });

/** Asks the running app through `quayside mcp` who it is: its serverInfo, or why it didn't answer. */
function hello(exe) {
  return new Promise((done) => {
    const child = spawn(exe, ["mcp"], { stdio: ["pipe", "pipe", "pipe"], env: appEnv(), windowsHide: true });
    let buffer = "";
    let settled = false;
    const finish = (value) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      child.stdin.end();
      setTimeout(() => child.exitCode === null && child.kill(), 3000).unref();
      done(value);
    };
    const timer = setTimeout(() => finish({ error: "no answer in 15 s" }), 15_000);
    child.on("error", (e) => finish({ error: e.message }));
    child.on("close", (code) => finish({ error: `quayside mcp exited with code ${code}` }));
    child.stdin.on("error", () => {});
    child.stdout.setEncoding("utf8");
    child.stdout.on("data", (chunk) => {
      buffer += chunk;
      for (let nl = buffer.indexOf("\n"); nl >= 0; nl = buffer.indexOf("\n")) {
        const line = buffer.slice(0, nl);
        buffer = buffer.slice(nl + 1);
        let message;
        try {
          message = JSON.parse(line);
        } catch {
          continue;
        }
        if (message.id === 1) finish(message.result?.serverInfo ? { info: message.result.serverInfo } : { error: message.error?.message ?? line });
      }
    });
    const initialize = { jsonrpc: "2.0", id: 1, method: "initialize", params: { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "install-check", version: "1" } } };
    child.stdin.write(`${JSON.stringify(initialize)}\n`);
  });
}

function running() {
  if (process.platform === "win32") {
    const r = spawnSync("tasklist", ["/FI", `IMAGENAME eq ${BINARY}.exe`, "/FO", "CSV", "/NH"], { encoding: "utf8", windowsHide: true });
    return (r.stdout ?? "").toLowerCase().includes(`"${BINARY}.exe"`);
  }
  if (process.platform === "linux") {
    // A process that quit keeps its name until its parent reaps it, and a container's first
    // process may never do that. Only one that hasn't quit counts.
    return readdirSync("/proc").some((pid) => {
      if (!/^\d+$/.test(pid)) return false;
      try {
        const stat = readFileSync(`/proc/${pid}/stat`, "utf8");
        const end = stat.lastIndexOf(")");
        return stat.slice(stat.indexOf("(") + 1, end) === BINARY && stat[end + 2] !== "Z";
      } catch {
        return false;
      }
    });
  }
  return spawnSync("pgrep", ["-x", BINARY]).status === 0;
}

function killAll() {
  if (process.platform === "win32") spawnSync("taskkill", ["/IM", `${BINARY}.exe`, "/T", "/F"], { stdio: "ignore", windowsHide: true });
  else spawnSync("pkill", ["-KILL", "-x", BINARY]);
}

async function stop(child) {
  if (child.exitCode === null && child.signalCode === null) {
    if (process.platform === "win32") spawnSync("taskkill", ["/PID", String(child.pid), "/T", "/F"], { stdio: "ignore", windowsHide: true });
    else {
      try {
        process.kill(-child.pid, "SIGTERM");
      } catch {
        // Already gone.
      }
    }
  }
  try {
    await waitFor(() => !running(), 20_000, `${BINARY} to quit`);
  } catch {
    killAll();
    await waitFor(() => !running(), 10_000, `${BINARY} to quit after it was killed`);
  }
}

/** On Linux, in a desktop session of its own: a D-Bus session bus (the single-instance lock) and an X display. */
function launcher(exe) {
  if (process.platform === "linux") return ["dbus-run-session", ["--", "xvfb-run", "-a", "-s", "-screen 0 1280x800x24", exe]];
  return [exe, []];
}

/** The records in Quayside's own log files. */
function logRecords() {
  if (!existsSync(LOG_DIR)) return [];
  return readdirSync(LOG_DIR)
    .filter((name) => name.endsWith(".jsonl"))
    .flatMap((name) => readFileSync(join(LOG_DIR, name), "utf8").split(/\r?\n/))
    .flatMap((line) => {
      try {
        return [JSON.parse(line)];
      } catch {
        return [];
      }
    });
}

/**
 * Starts Quayside, waits for its MCP server to answer as `version`, keeps it running for HOLD
 * seconds, checks it still answers and that its window loaded, then stops it. With `quayside`, a
 * version that has the command line, it also asks `quayside status --json` while the app runs.
 * Returns the seconds it took to answer, and what the command line said.
 */
async function launch(exe, version, name, quayside = null) {
  const out = openSync(join(logs, `${name}.log`), "w");
  const [cmd, args] = launcher(exe);
  const started = performance.now();
  const since = Date.now() - 2000;
  const child = spawn(cmd, args, { stdio: ["ignore", out, out], env: appEnv(), detached: process.platform !== "win32" });
  closeSync(out);
  let exited = null;
  child.on("exit", (code, signal) => (exited = signal ?? `code ${code}`));
  child.on("error", (e) => (exited = e.message));
  const elapsed = () => (performance.now() - started) / 1000;
  try {
    let answer;
    while (!answer?.info) {
      if (exited) throw new Error(`Quayside quit with ${exited} before its MCP server answered (${name}.log has its output)`);
      if (elapsed() > STARTUP_TIMEOUT) throw new Error(`Quayside's MCP server didn't answer in ${STARTUP_TIMEOUT} s: ${answer?.error}`);
      answer = await hello(exe);
      if (!answer.info) await sleep(500);
    }
    const ready = elapsed();
    if (answer.info.version !== version) throw new Error(`The running app is ${answer.info.name} ${answer.info.version}, not ${version}`);
    if (ready > STARTUP_BUDGET) throw new Error(`Quayside answered after ${seconds(ready)}, over its ${STARTUP_BUDGET} s budget`);
    let said = "";
    if (quayside) {
      // 4: Quayside answers but no engine is ready, as on a runner without one.
      const asked = performance.now();
      const printed = quayside(["status", "--json"], { ok: [0, 4] });
      let status = null;
      try {
        status = JSON.parse(printed);
      } catch {
        // Reported below with what it printed.
      }
      if (status?.running !== true || status.version !== version) throw new Error(`quayside status --json printed ${printed.trim().slice(0, 400) || "nothing"}`);
      said = `quayside status --json answered in ${seconds((performance.now() - asked) / 1000)}`;
    }
    for (const until = performance.now() + HOLD * 1000; performance.now() < until; await sleep(500)) {
      if (exited) throw new Error(`Quayside quit with ${exited} ${seconds(elapsed())} after starting`);
    }
    const again = await hello(exe);
    if (!again.info) throw new Error(`Quayside stopped answering after ${seconds(elapsed())}: ${again.error}`);
    // The window looks for engines as soon as its page loads; the backend logs each look.
    if (!logRecords().some((r) => r.operation === "engine.detect" && r.at >= since)) {
      throw new Error(`Quayside's window never looked for engines, so its page didn't load (${name}.log has the app's output)`);
    }
    return { ready, said };
  } finally {
    await stop(child);
    if (existsSync(LOG_DIR)) cpSync(LOG_DIR, join(logs, `${name}-app-logs`), { recursive: true });
  }
}

/** Turns on the MCP server, as its switch on the AI page does, in the folder `version` keeps its settings in. */
function turnOnMcp(version) {
  const dir = dataDirOf(version);
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(dir, "mcp.json"), `${JSON.stringify({ enabled: true })}\n`);
}

/** Every file `version` keeps in its data folder, relative to it, and in its log folder, with their SHA-256. */
function snapshot(version) {
  const dir = dataDirOf(version);
  const data = Object.fromEntries(filesUnder(dir).map((rel) => [rel, sha256(join(dir, rel))]));
  const logged = Object.fromEntries(filesUnder(LOG_DIR).map((rel) => [join(LOG_DIR, rel), sha256(join(LOG_DIR, rel))]));
  return { dir, data, logged };
}

/**
 * Checks that what `kept` recorded is where `version` keeps it: the same folder, or moved from the
 * config folder to ~/.quayside with nothing but what stays left behind. Returns how it went.
 */
function keptBy(kept, version) {
  const dir = dataDirOf(version);
  const moved = dir !== kept.dir;
  const stays = (rel) => moved && STAYS.some((s) => rel === s || rel.startsWith(`${s}/`));
  const missing = [
    ...Object.keys(kept.data).map((rel) => join(stays(rel) ? kept.dir : dir, rel)),
    ...Object.keys(kept.logged),
  ].filter((file) => !existsSync(file));
  if (missing.length) throw new Error(`${version} lost what the version before left: ${missing.join(", ")}`);
  if (kept.data["mcp.json"] && sha256(join(dir, "mcp.json")) !== kept.data["mcp.json"]) throw new Error(`mcp.json changed in the upgrade`);
  if (moved) {
    const left = filesUnder(kept.dir).filter((rel) => !stays(rel));
    if (left.length) throw new Error(`${version} didn't move ${left.join(", ")} from ${kept.dir} to ${dir}`);
    return `moved all ${Object.keys(kept.data).length} files from ${kept.dir.replace(home, "~")} to ${dir.replace(home, "~")}`;
  }
  return `all ${Object.keys(kept.data).length} files in ${dir.replace(home, "~")} are still there`;
}

// --- What's left ------------------------------------------------------------------------------------

function leftovers(skip) {
  const found = findNamed(leftoverRoots(), new RegExp(PRODUCT, "i"), skip);
  if (process.platform === "win32") found.push(...registryLeftovers());
  return found;
}

/** What `mimeapps.list` and `mimeinfo.cache` still say about Quayside's links, which no file name shows. */
function linkLines() {
  if (process.platform !== "linux") return [];
  const lists = [join(env.XDG_CONFIG_HOME || join(home, ".config"), "mimeapps.list"), join(APPLICATIONS, "mimeapps.list"), join(APPLICATIONS, "mimeinfo.cache")];
  return lists
    .filter((list) => existsSync(list))
    .flatMap((list) =>
      readFileSync(list, "utf8")
        .split(/\r?\n/)
        .filter((l) => SCHEMES.some((s) => l.startsWith(`x-scheme-handler/${s}=`)) || l.includes(basename(HANDLER)))
        .map((l) => `${list.replace(home, "~")}: ${l}`),
    );
}

/** The desktop file xdg-mime opens `scheme` links with, as a browser finds it, or "" for none. */
function linkHandler(scheme) {
  const r = spawnSync("xdg-mime", ["query", "default", `x-scheme-handler/${scheme}`], { encoding: "utf8" });
  return r.status === 0 ? (r.stdout.split(/\r?\n/)[0] ?? "").trim() : "";
}

/**
 * A package's links: its desktop file in /usr/share/applications declares every scheme and opens
 * them, and no handler of Quayside's is in the user's folders, where releases up to 0.11.2 put
 * one at their first start. Returns what it found.
 */
function packageLinks(info) {
  const desktop = info.files.filter((f) => f.startsWith("/usr/share/applications/") && f.endsWith(".desktop"));
  if (desktop.length !== 1) throw new Error(`The package installs ${desktop.length} desktop files: ${desktop.join(", ") || "none"}`);
  const own = basename(desktop[0]);
  const missing = SCHEMES.filter((s) => !new RegExp(`^MimeType=(.*;)?x-scheme-handler/${s}(;|$)`, "m").test(readFileSync(desktop[0], "utf8")));
  if (missing.length) throw new Error(`${desktop[0]} doesn't declare ${missing.map((s) => `x-scheme-handler/${s}`).join(", ")}`);
  if (existsSync(HANDLER)) throw new Error(`${HANDLER.replace(home, "~")} is still there`);
  const named = linkLines().filter((l) => l.includes(basename(HANDLER)));
  if (named.length) throw new Error(`Still naming the old handler: ${named.join("; ")}`);
  const wrong = SCHEMES.map((s) => [s, linkHandler(s)]).filter(([, file]) => file !== own);
  if (wrong.length) throw new Error(wrong.map(([s, file]) => `xdg-mime opens ${s}:// links with ${file || "nothing"}, not ${own}`).join("; "));
  return `xdg-mime opens ${SCHEMES.map((s) => `${s}://`).join(" and ")} links with ${own}, and nothing of Quayside's is in ${APPLICATIONS.replace(home, "~")}`;
}

/** The AppImage registers itself for links, since nothing installs a desktop file for it. */
function appImageLinks() {
  if (!existsSync(HANDLER)) throw new Error(`The AppImage didn't register itself for links: ${HANDLER.replace(home, "~")} isn't there`);
  const wrong = SCHEMES.map((s) => [s, linkHandler(s)]).filter(([, file]) => file !== basename(HANDLER));
  if (wrong.length) throw new Error(wrong.map(([s, file]) => `xdg-mime opens ${s}:// links with ${file || "nothing"}, not ${basename(HANDLER)}`).join("; "));
  return `xdg-mime opens ${SCHEMES.map((s) => `${s}://`).join(" and ")} links with ${basename(HANDLER)}`;
}

/** Fails when uninstalling a package left a handler or a line about Quayside's links in the user's folders. */
function packageLeftNoLinks(found) {
  const handlers = found.filter((f) => f.startsWith(APPLICATIONS));
  const lines = linkLines();
  if (handlers.length || lines.length) throw new Error(`Uninstalling the package left ${[...handlers, ...lines].join(", ")}`);
}

/**
 * Runs the Uninstall section's command for this OS, and the AppImage's after it for an AppImage.
 * Their exit codes don't decide anything: Remove-Item reports the folders that were never there,
 * and what's left afterwards is what counts.
 */
function runRemoval(kind) {
  const blocks = removalCommands(readFileSync(INSTALL_DOC, "utf8"));
  const block = blocks[process.platform];
  if (!block) throw new Error(`install.md's Uninstall section has no command for ${process.platform}: write it after a line starting "On ${Object.keys(DOC_OS).find((k) => DOC_OS[k] === process.platform)}"`);
  if (kind === "appimage" && !blocks.appimage) throw new Error('install.md\'s Uninstall section has no command for the AppImage: write it after a line starting "For the AppImage"');
  const code = [block, kind === "appimage" ? blocks.appimage : null].filter(Boolean).map((b) => b.code);
  for (const c of code) {
    if (process.platform === "win32") exec("powershell.exe", ["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", c], { ok: [0, 1] });
    else exec("sh", ["-c", c], { ok: [0, 1] });
  }
  return code.join("\n");
}

// --- The check --------------------------------------------------------------------------------------

const arg = (name, fallback) => {
  const i = process.argv.indexOf(`--${name}`);
  return i > 0 && i + 1 < process.argv.length ? process.argv[i + 1] : fallback;
};

async function check() {
  const kind = arg("kind");
  if (!KINDS[kind]) throw new Error(`--kind is one of ${Object.keys(KINDS).join(", ")}`);
  if (KINDS[kind].os !== process.platform) throw new Error(`${kind} installers are for ${KINDS[kind].os}, and this is ${process.platform}`);
  if (!env.GITHUB_ACTIONS && !process.argv.includes("--on-this-machine")) {
    throw new Error("This installs and removes Quayside and deletes its settings and data. Run it on a machine you can throw away, with --on-this-machine.");
  }
  const from = arg("from");
  const to = arg("to");
  if (!from || !to) throw new Error("Pass --from <release tag> and --to <release tag or folder of installers>");
  const work = resolve(arg("work", "install-check"));
  logs = resolve(arg("logs", join(work, "logs")));
  mkdirSync(logs, { recursive: true });

  const impl = installers[kind];
  const arch = process.arch;
  const pattern = installerPattern(kind, arch);
  const platform = { win32: "Windows", darwin: "macOS", linux: "Linux" }[process.platform];
  const title = `${platform} ${arch}, ${KINDS[kind].title}`;
  const skip = [env.GITHUB_WORKSPACE, work, env.RUNNER_TEMP, env.RUNNER_TOOL_CACHE, root].filter(Boolean).map((p) => resolve(p));

  const steps = [];
  let failed = false;
  const step = async (name, fn) => {
    if (failed) return steps.push({ name, result: "skipped" });
    console.log(`::group::${name}`);
    const t0 = performance.now();
    try {
      const detail = await fn();
      steps.push({ name, result: "passed", took: (performance.now() - t0) / 1000, detail });
      say(`PASS ${name}${detail ? `: ${detail}` : ""}`);
    } catch (e) {
      failed = true;
      steps.push({ name, result: "failed", took: (performance.now() - t0) / 1000, detail: e.message });
      console.log(`::error title=${title}::${name}: ${e.message.replaceAll("\n", "%0A")}`);
    } finally {
      console.log("::endgroup::");
    }
  };

  const before = leftovers(skip);
  if (before.length || running()) throw new Error(`This machine already has Quayside or its data: ${before.join(", ") || "it's running"}`);
  // The setup.exe adds its bin folder to this and uninstalling takes exactly that out again.
  const pathBefore = process.platform === "win32" ? userPath() : null;

  let oldFile;
  let newFile;
  let oldVersion = from.replace(/^v/, "");
  let newVersion = arg("to-version");
  const sizes = {};
  await step(`Get ${from} and the installer to check`, async () => {
    oldFile = await download(from, pattern, join(work, "from"));
    newFile = existsSync(to) && statSync(to).isDirectory() ? findInstaller(resolve(to), pattern) : await download(to, pattern, join(work, "to"));
    newVersion ??= existsSync(to) ? versionInName(basename(newFile)) : to.replace(/^v/, "");
    oldVersion = normalize(oldVersion);
    sizes.installer = statSync(newFile).size;
    return `${basename(oldFile)} and ${basename(newFile)} (${mb(sizes.installer)})`;
  });

  let info;
  const verify = (version, file) => {
    info = impl.installed(file);
    if (info.version !== null && normalize(info.version) !== normalize(version)) throw new Error(`The installed version is ${info.version}, not ${version}`);
    if (info.fileVersion && normalize(info.fileVersion) !== normalize(version)) throw new Error(`${info.exe} is version ${info.fileVersion}, not ${version}`);
    if (!existsSync(info.exe)) throw new Error(`${info.exe} isn't there`);
    if (process.platform === "win32" && !info.shortcuts.some((s) => /Start Menu/i.test(s))) throw new Error(`No ${PRODUCT} shortcut in the Start menu`);
    return info;
  };
  const gone = () => {
    const still = [...info.files, ...(info.shortcuts ?? [])].filter((f) => existsSync(f));
    if (process.platform === "win32") still.push(...registryLeftovers().filter((k) => info.registry.includes(k) || k.includes("\\Uninstall\\")));
    if (impl === installers.deb || impl === installers.rpm) {
      const name = packageName(kind, oldFile);
      const status = spawnSync(kind === "deb" ? "dpkg-query" : "rpm", kind === "deb" ? ["-W", "-f=${Status}", name] : ["-q", name], { encoding: "utf8" });
      if (status.status === 0 && (kind === "rpm" || status.stdout.includes("install ok installed"))) still.push(`the ${name} package`);
    }
    if (still.length) throw new Error(`Still there after uninstalling: ${[...new Set(still)].join(", ")}`);
    if (pathBefore !== null && userPath() !== pathBefore) throw new Error(`Uninstalling left the user PATH as ${JSON.stringify(userPath())}, not ${JSON.stringify(pathBefore)} as it was before installing`);
  };
  const left = (list) => (list.length ? list.map((p) => `\`${p.replace(home, "~")}\``).join(", ") : "nothing");
  // Where the installer puts quayside, and that a terminal runs it. Returns how to run it again, or
  // nothing for a release without the command line.
  const onPath = ["nsis", "deb", "rpm"].includes(kind);
  const commandLine = (version) => {
    if (!hasCommandLine(version)) return { quayside: null, said: `${version} has no command line` };
    const quayside = quaysideFor(kind, info);
    const notes = [];
    if (kind === "nsis") {
      const bin = join(info.dir, "bin");
      const count = entriesFor(userPath(), bin);
      if (count !== 1) throw new Error(`The user PATH has ${count} entries for ${bin}, not 1: ${userPath()}`);
      notes.push(`the user PATH has \`${bin.replace(home, "~")}\` once`);
    }
    if (kind === "msi" && userPath() !== pathBefore) throw new Error(`The MSI changed the user PATH to ${JSON.stringify(userPath())}`);
    if (onPath) {
      const found = quayside([], { which: true }).split(/\r?\n/)[0].trim();
      const expected = kind === "nsis" ? join(info.dir, "bin", "quayside.cmd") : `/usr/bin/${BINARY}`;
      // Fedora puts /usr/sbin, a link to /usr/bin, first on root's PATH: the same program either way.
      const real = (p) => (existsSync(p) ? realpathSync(p) : p).toLowerCase();
      if (!found || real(found) !== real(expected)) throw new Error(`A new terminal finds ${found || "nothing"} for quayside, not ${expected}`);
    }
    const started = performance.now();
    const printed = quayside(["--version"]).trim();
    if (printed !== `quayside ${version}`) throw new Error(`quayside --version printed ${printed || "nothing"}, not quayside ${version}`);
    notes.unshift(`\`quayside --version\` ${onPath ? "in a new terminal" : "where it's installed"} printed ${version} in ${seconds((performance.now() - started) / 1000)}`);
    return { quayside, said: notes.join("; ") };
  };
  const runsWhere = onPath ? "runs from a new terminal" : "runs where it's installed";

  // 1. The release people have now.
  await step(`Install ${oldVersion}`, () => {
    const how = impl.install(oldFile, { upgrade: false });
    verify(oldVersion, oldFile);
    return how;
  });
  let kept;
  // Releases up to 0.11.2 registered every Linux copy for links at its first start (src-tauri/src/links/xdg.rs).
  let registered = false;
  await step(`${oldVersion} starts and keeps running`, async () => {
    turnOnMcp(oldVersion);
    const { ready } = await launch(info.exe, oldVersion, "from");
    kept = snapshot(oldVersion);
    registered = process.platform === "linux" && existsSync(HANDLER);
    return [
      `answered as ${oldVersion} after ${seconds(ready)}; it keeps ${Object.keys(kept.data).length} files in ${kept.dir.replace(home, "~")}`,
      registered ? `it registered ${HANDLER.replace(home, "~")} for links` : "",
    ]
      .filter(Boolean)
      .join("; ");
  });

  // 2. The upgrade.
  await step(`Upgrade to ${newVersion}`, async () => {
    const how = await impl.install(newFile, { upgrade: true });
    verify(newVersion, newFile);
    sizes.installed = info.installedSize ?? info.files.reduce((sum, f) => sum + sizeOf(f), 0);
    return how;
  });
  let quayside;
  await step(`quayside ${runsWhere} after the upgrade`, () => {
    const cli = commandLine(newVersion);
    quayside = cli.quayside;
    return cli.said;
  });
  await step(`${newVersion} starts with ${oldVersion}'s settings and data`, async () => {
    const { ready, said } = await launch(info.exe, newVersion, "upgraded", quayside);
    sizes.ready = ready;
    return [`answered as ${newVersion} after ${seconds(ready)}`, keptBy(kept, newVersion), said].filter(Boolean).join("; ");
  });
  const packaged = kind === "deb" || kind === "rpm";
  const links = SCHEMES.map((s) => `${s}://`).join(" and ");
  if (packaged) {
    await step(`The package opens ${links} links after the upgrade`, () => [registered ? `${newVersion} removed the handler ${oldVersion} registered` : "", packageLinks(info)].filter(Boolean).join("; "));
  }
  if (kind === "appimage") await step(`The AppImage registers itself for ${links} links`, () => appImageLinks());

  // 3. Uninstalling, and what stays.
  let removedWith;
  await step("Uninstall", async () => {
    const how = await impl.uninstall(info, { fresh: false }, newFile);
    gone();
    const found = leftovers(skip);
    if (packaged) packageLeftNoLinks(found);
    return `${how}; left ${left(found)}`;
  });
  await step("install.md's command removes what's left", () => {
    removedWith = runRemoval(kind);
    const found = leftovers(skip);
    if (found.length) throw new Error(`Uninstalling left ${found.join(", ")}, and install.md's Uninstall section doesn't remove it`);
    const lines = linkLines();
    if (lines.length) throw new Error(`Uninstalling left ${lines.join("; ")}, and install.md's Uninstall section doesn't remove it`);
    return "";
  });

  // 4. A first install of the new version.
  await step(`Install ${newVersion} on a clean machine`, () => {
    const how = impl.install(newFile, { upgrade: false });
    verify(newVersion, newFile);
    return how;
  });
  await step(`quayside ${runsWhere} after a first install`, () => {
    const cli = commandLine(newVersion);
    quayside = cli.quayside;
    return cli.said;
  });
  await step(`${newVersion} starts on a clean machine`, async () => {
    turnOnMcp(newVersion);
    const { ready, said } = await launch(info.exe, newVersion, "fresh", quayside);
    return [`answered after ${seconds(ready)}`, said].filter(Boolean).join("; ");
  });
  if (packaged) await step(`The package opens ${links} links on a clean machine`, () => packageLinks(info));
  await step(kind === "nsis" ? "Uninstall with Delete the application data" : "Uninstall again", async () => {
    const how = await impl.uninstall(info, { fresh: true }, newFile);
    gone();
    const found = leftovers(skip);
    if (packaged) packageLeftNoLinks(found);
    // The setup.exe's option deletes the app's own folders, which never include ~/.quayside.
    const expected = usesConfigDir(newVersion) ? [] : [DATA_DIR];
    if (kind === "nsis" && found.join("\n") !== expected.join("\n")) throw new Error(`Expected ${expected.join(", ") || "nothing"} to stay, found ${found.join(", ") || "nothing"}`);
    runRemoval(kind);
    const after = [...leftovers(skip), ...linkLines()];
    if (after.length) throw new Error(`install.md's command left ${after.join(", ")}`);
    return `${how}; left ${left(found)}${found.length ? ", which install.md's command removed" : ""}`;
  });

  if (failed) {
    killAll();
    crashReports();
  }
  summary({ title, from: oldVersion, to: newVersion, steps, sizes, removedWith });
  writeFileSync(join(logs, "result.json"), `${JSON.stringify({ kind, arch, from: oldVersion, to: newVersion, sizes, steps }, null, 2)}\n`);
  return failed ? 1 : 0;
}

function crashReports() {
  if (process.platform !== "darwin") return;
  for (const dir of [join(home, "Library", "Logs", "DiagnosticReports"), "/Library/Logs/DiagnosticReports"]) {
    for (const name of existsSync(dir) ? readdirSync(dir) : []) {
      if (!new RegExp(BINARY, "i").test(name)) continue;
      console.log(`===== ${join(dir, name)}\n${readFileSync(join(dir, name), "utf8").slice(0, 20000)}`);
      copyFileSync(join(dir, name), join(logs, name));
    }
  }
}

const ICON = { passed: "✅ Passed", failed: "❌ Failed", skipped: "➖ Didn't run" };

function summary({ title, from, to, steps, sizes, removedWith }) {
  const cell = (s) => String(s ?? "").replaceAll("|", "&#124;").replaceAll("\n", " ");
  const md = [
    `## ${title}: ${from} -> ${to}`,
    "",
    "| Step | Result | Took | Details |",
    "|---|---|---|---|",
    ...steps.map((s) => `| ${cell(s.name)} | ${ICON[s.result]} | ${s.took === undefined ? "" : seconds(s.took)} | ${cell(s.detail)} |`),
    "",
  ];
  const facts = [];
  if (sizes.installer) facts.push(`The installer is ${mb(sizes.installer)}`);
  if (sizes.installed) facts.push(`it installs ${mb(sizes.installed)}`);
  if (facts.length) md.push(`${facts.join(" and ")}.`, "");
  if (removedWith) md.push("What stays after uninstalling was removed with install.md's command:", "", "```", removedWith, "```", "");
  const text = `${md.join("\n")}\n`;
  console.log(text);
  if (env.GITHUB_STEP_SUMMARY) appendFileSync(env.GITHUB_STEP_SUMMARY, text);
}

// --- The plan ---------------------------------------------------------------------------------------

/**
 * The check jobs for each platform, as GitHub matrices. A branch build has the x64 installers and
 * the Apple silicon DMG; a published release also has Arm64 installers for Windows and Linux and
 * the Intel DMG, which take no build to check.
 */
export function checkMatrices(build) {
  const webkit = "libwebkit2gtk-4.1-0";
  const jobs = {
    windows: [
      { kind: "nsis", name: "setup.exe", os: "windows-latest" },
      { kind: "msi", name: "MSI", os: "windows-latest" },
    ],
    ubuntu: [
      { kind: "deb", name: ".deb", os: "ubuntu-latest" },
      { kind: "appimage", name: "AppImage", os: "ubuntu-latest", system: webkit },
    ],
    fedora: [{ kind: "rpm", name: ".rpm", os: "ubuntu-latest" }],
    macos: [{ kind: "dmg", name: "DMG", os: "macos-latest" }],
  };
  if (!build) {
    jobs.windows.push({ kind: "nsis", name: "setup.exe (Arm64)", os: "windows-11-arm" }, { kind: "msi", name: "MSI (Arm64)", os: "windows-11-arm" });
    jobs.ubuntu.push({ kind: "deb", name: ".deb (Arm64)", os: "ubuntu-26.04-arm" }, { kind: "appimage", name: "AppImage (Arm64)", os: "ubuntu-26.04-arm", system: webkit });
    jobs.fedora.push({ kind: "rpm", name: ".rpm (Arm64)", os: "ubuntu-26.04-arm" });
    jobs.macos.push({ kind: "dmg", name: "DMG (Intel)", os: "macos-26-intel" });
  }
  return Object.fromEntries(Object.entries(jobs).map(([job, include]) => [job, JSON.stringify({ include })]));
}

async function plan() {
  const tag = (env.TAG ?? "").trim();
  const from = (env.FROM ?? "").trim();
  const releases = (await github(`repos/${repo}/releases?per_page=100`)).filter((r) => !r.draft && VERSION.test(r.tag_name));
  const versions = releases.map((r) => r.tag_name.replace(/^v/, ""));
  if (tag && !releases.some((r) => r.tag_name === tag)) throw new Error(`${tag} isn't a published release of ${repo}`);
  if (from && !releases.some((r) => r.tag_name === from)) throw new Error(`${from} isn't a published release of ${repo}`);
  let version = tag.replace(/^v/, "");
  // A Stable release upgrades from the Stable one before it, a preview from any release before it.
  const fromVersion = from ? from.replace(/^v/, "") : tag ? previousVersion(versions, version) : newestStable(versions);
  if (!fromVersion) throw new Error(`${repo} has no published release before ${version || "this build"} to upgrade from`);
  const previous = releases.find((r) => r.tag_name.replace(/^v/, "") === fromVersion);
  const build = !tag;
  if (build) version = buildVersion(conf.version, fromVersion);
  if (compareVersions(version, fromVersion) <= 0) throw new Error(`${version} isn't newer than ${fromVersion}, so there's no upgrade to check`);
  const out = { version, from: previous.tag_name, to: tag, build: String(build), bump: String(build && version !== conf.version), ...checkMatrices(build) };
  console.log(JSON.stringify(out, null, 2));
  if (env.GITHUB_OUTPUT) appendFileSync(env.GITHUB_OUTPUT, Object.entries(out).map(([k, v]) => `${k}=${v}\n`).join(""));
  if (env.GITHUB_STEP_SUMMARY) {
    const what = build
      ? `Quayside ${version}, built from \`${env.GITHUB_REF_NAME ?? "this branch"}\`${out.bump === "true" ? ` (its version, ${conf.version}, is already out, so the build gets the next one)` : ""}`
      : `Quayside ${version} as published`;
    appendFileSync(env.GITHUB_STEP_SUMMARY, `## Install checks\n\n${what}, upgrading from [${previous.tag_name}](${previous.html_url}).\n\n`);
  }
  return 0;
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  const command = { plan, check }[process.argv[2]];
  if (!command) {
    console.error("Usage: node e2e/install.mjs plan | check --kind <nsis|msi|deb|rpm|appimage|dmg> --from <tag> --to <tag|folder> [--to-version x.y.z]");
    process.exit(2);
  }
  command().then(
    (code) => process.exit(code),
    (e) => {
      console.error(`install: ${e.message}`);
      process.exit(1);
    },
  );
}
