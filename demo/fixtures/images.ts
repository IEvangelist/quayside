/**
 * Images and their layers. Each image is a list of Dockerfile steps; steps that make a layer list
 * the files they add, change or remove. Layer trees, sizes, inspect output, history and container
 * filesystems are all derived from these, so every view of an image agrees with the others.
 */
import type { ComparePair, CompareEvent, CompareLayers, CompareRow, CompareSemantic, CompareTotals, EfficiencySighting, EfficiencySuggestion, HistoryEntry, Image, ImageEfficiency, ImageLayers, LayerNode, LayerTree, CompareOs, PinOwner, TextDiff } from "../../src/lib/api";
import { scenario } from "./params";
import { DAY, HOUR, MIN, ago, hex, isoAgo, rng, sha } from "./util";

export interface FileDef {
  path: string;
  size?: number;
  kind?: "file" | "dir" | "symlink";
  link?: string;
  mode?: number;
  uid?: number;
  gid?: number;
  removed?: boolean;
}

export interface StepDef {
  instruction: string;
  /** Files this step writes; undefined for config-only steps (ENV, CMD…), which make no layer. */
  files?: FileDef[];
}

export interface ImageDef {
  repository: string | null;
  tag: string | null;
  seed: string;
  createdAgo: number;
  /** Shown in Images as the image's digest on its registry; local builds have none. */
  registry: boolean;
  steps: StepDef[];
  config: {
    env: string[];
    cmd: string[] | null;
    entrypoint: string[] | null;
    workdir: string;
    user: string;
    exposed: string[];
    volumes: string[];
    labels: Record<string, string>;
    healthcheck?: string[];
  };
}

// ───────────── File list builders ─────────────

const f = (path: string, size: number, mode = 0o644, extra: Partial<FileDef> = {}): FileDef => ({ path, size, mode, ...extra });
const x = (path: string, size: number, extra: Partial<FileDef> = {}): FileDef => ({ path, size, mode: 0o755, ...extra });
const d = (path: string, extra: Partial<FileDef> = {}): FileDef => ({ path, kind: "dir", mode: 0o755, ...extra });
const l = (path: string, link: string): FileDef => ({ path, kind: "symlink", link, mode: 0o777, size: link.length });
const gone = (path: string, kind: FileDef["kind"] = "file"): FileDef => ({ path, kind, removed: true, size: 0 });

/** Plausible sizes for many small files, stable per seed. */
function spread(seed: string, paths: string[], min: number, max: number, mode = 0o644, extra: Partial<FileDef> = {}): FileDef[] {
  const next = rng(seed);
  return paths.map((p) => f(p, Math.round(min + (max - min) * next() ** 2), mode, extra));
}

const BUSYBOX_APPLETS = ["sh", "ash", "cat", "chgrp", "chmod", "chown", "cp", "date", "dd", "df", "dmesg", "echo", "egrep", "false", "fgrep", "grep", "gunzip", "gzip", "hostname", "kill", "ln", "ls", "mkdir", "mknod", "more", "mount", "mv", "netstat", "pidof", "ping", "ps", "pwd", "rm", "rmdir", "sed", "sleep", "stat", "stty", "su", "sync", "tar", "touch", "true", "umount", "uname", "usleep", "vi", "watch", "zcat"];
const USR_BIN_APPLETS = ["[", "awk", "basename", "bc", "cksum", "clear", "cut", "diff", "dirname", "du", "env", "expr", "find", "free", "head", "hexdump", "id", "install", "less", "nc", "nl", "nproc", "nslookup", "od", "printf", "readlink", "realpath", "seq", "sha256sum", "sort", "split", "strings", "tail", "tee", "test", "time", "top", "tr", "tty", "uniq", "unzip", "uptime", "vi", "wc", "wget", "which", "whoami", "xargs", "yes"];

export function alpineRoot(): FileDef[] {
  return [
    ...["bin", "dev", "etc", "home", "lib", "media", "mnt", "opt", "proc", "root", "run", "sbin", "srv", "sys", "tmp", "usr", "var"].map((p) => d(`/${p}`, p === "tmp" ? { mode: 0o1777 } : p === "root" ? { mode: 0o700 } : {})),
    x("/bin/busybox", 808_712),
    ...BUSYBOX_APPLETS.map((a) => l(`/bin/${a}`, "/bin/busybox")),
    f("/etc/alpine-release", 7),
    f("/etc/apk/arch", 7),
    f("/etc/apk/keys/alpine-devel@lists.alpinelinux.org-6165ee59.rsa.pub", 451),
    f("/etc/apk/keys/alpine-devel@lists.alpinelinux.org-61666e3f.rsa.pub", 451),
    f("/etc/apk/protected_paths.d/alpine-baselayout.list", 51),
    f("/etc/apk/repositories", 104),
    f("/etc/apk/world", 66),
    f("/etc/busybox-paths.d/busybox", 2_394),
    f("/etc/fstab", 89),
    f("/etc/group", 697),
    f("/etc/hostname", 10),
    f("/etc/hosts", 79),
    f("/etc/inittab", 570),
    f("/etc/issue", 54),
    f("/etc/logrotate.d/acpid", 140),
    f("/etc/modprobe.d/aliases.conf", 1_329),
    f("/etc/motd", 283),
    f("/etc/nsswitch.conf", 205),
    f("/etc/os-release", 186),
    f("/etc/passwd", 1_172),
    f("/etc/profile", 1_350),
    f("/etc/profile.d/20locale.sh", 61),
    f("/etc/profile.d/color_prompt.sh.disabled", 295),
    f("/etc/protocols", 3_164),
    f("/etc/securetty", 38),
    f("/etc/services", 12_813),
    f("/etc/shadow", 422, 0o640, { gid: 42 }),
    f("/etc/shells", 38),
    f("/etc/ssl/certs/ca-certificates.crt", 219_042),
    f("/etc/ssl/ct_log_list.cnf", 412),
    f("/etc/ssl/openssl.cnf", 12_292),
    f("/etc/sysctl.conf", 53),
    f("/etc/udhcpc/udhcpc.conf", 1_093),
    x("/lib/ld-musl-x86_64.so.1", 666_664),
    l("/lib/libc.musl-x86_64.so.1", "ld-musl-x86_64.so.1"),
    x("/lib/libcrypto.so.3", 4_629_240),
    x("/lib/libssl.so.3", 698_656),
    l("/lib/libz.so.1", "libz.so.1.3.1"),
    x("/lib/libz.so.1.3.1", 100_440),
    f("/lib/apk/db/installed", 24_310),
    f("/lib/apk/db/lock", 0, 0o600),
    f("/lib/apk/db/scripts.tar", 13_312),
    f("/lib/apk/db/triggers", 70),
    f("/lib/sysctl.d/00-alpine.conf", 1_278),
    x("/sbin/apk", 149_664),
    x("/sbin/ldconfig", 393),
    ...["init", "ifconfig", "ip", "halt", "reboot", "poweroff", "sysctl", "syslogd"].map((a) => l(`/sbin/${a}`, "/bin/busybox")),
    ...USR_BIN_APPLETS.map((a) => l(`/usr/bin/${a}`, "/bin/busybox")),
    x("/usr/bin/getconf", 34_432),
    x("/usr/bin/getent", 50_128),
    x("/usr/bin/iconv", 22_088),
    x("/usr/bin/ldd", 54),
    x("/usr/bin/scanelf", 75_232),
    x("/usr/bin/ssl_client", 14_248),
    x("/usr/lib/libapk.so.2.14.0", 231_096),
    x("/usr/lib/engines-3/afalg.so", 18_048),
    x("/usr/lib/engines-3/loader_attic.so", 34_512),
    x("/usr/lib/engines-3/padlock.so", 14_104),
    x("/usr/lib/ossl-modules/legacy.so", 130_888),
    f("/usr/lib/os-release", 186),
    f("/usr/share/apk/keys/alpine-devel@lists.alpinelinux.org-6165ee59.rsa.pub", 451),
    f("/usr/share/udhcpc/default.script", 3_536, 0o755),
    d("/var/cache/apk"),
    d("/var/cache/misc"),
    d("/var/empty", { mode: 0o555 }),
    d("/var/lib/misc"),
    d("/var/lib/udhcpd"),
    d("/var/local"),
    d("/var/lock/subsys"),
    d("/var/log"),
    d("/var/mail"),
    d("/var/opt"),
    l("/var/run", "/run"),
    f("/var/spool/cron/crontabs/root", 283, 0o600),
    d("/var/tmp", { mode: 0o1777 }),
  ];
}

const DEB_BINS = ["apt", "apt-cache", "apt-config", "apt-get", "apt-key", "apt-mark", "base32", "base64", "bash", "basename", "cat", "chgrp", "chmod", "chown", "chroot", "cksum", "comm", "cp", "csplit", "cut", "dash", "date", "dd", "df", "diff", "dir", "dircolors", "dirname", "dpkg", "dpkg-deb", "dpkg-divert", "dpkg-query", "dpkg-split", "du", "echo", "env", "expand", "expr", "factor", "false", "find", "fmt", "fold", "getconf", "gpgv", "grep", "groups", "gunzip", "gzip", "head", "hostid", "hostname", "id", "install", "join", "kill", "link", "ln", "locale", "logname", "ls", "md5sum", "mkdir", "mkfifo", "mknod", "mktemp", "more", "mount", "mv", "nice", "nl", "nohup", "nproc", "numfmt", "od", "paste", "perl", "pinky", "pr", "printenv", "printf", "ptx", "pwd", "readlink", "realpath", "rm", "rmdir", "sed", "seq", "sha1sum", "sha256sum", "sha512sum", "shred", "shuf", "sleep", "sort", "split", "stat", "stty", "sum", "sync", "tac", "tail", "tar", "tee", "test", "timeout", "touch", "tr", "true", "truncate", "tsort", "tty", "uname", "unexpand", "uniq", "unlink", "users", "vdir", "wc", "who", "whoami", "xargs", "yes", "zcat"];
const DEB_LIBS = ["libacl.so.1.1.2301", "libapt-pkg.so.6.0.0", "libattr.so.1.1.2501", "libaudit.so.1.0.0", "libblkid.so.1.1.0", "libbz2.so.1.0.4", "libc.so.6", "libcap-ng.so.0.0.0", "libcap.so.2.66", "libcrypt.so.1.1.0", "libdb-5.3.so", "libdebconfclient.so.0.0.0", "libgcc_s.so.1", "libgcrypt.so.20.4.1", "libgmp.so.10.4.1", "libgnutls.so.30.34.3", "libgpg-error.so.0.33.1", "libhogweed.so.6.6", "libidn2.so.0.3.8", "liblz4.so.1.9.4", "liblzma.so.5.4.1", "libm.so.6", "libmd.so.0.0.5", "libmount.so.1.1.0", "libnettle.so.8.6", "libp11-kit.so.0.3.0", "libpam.so.0.85.1", "libpcre2-8.so.0.11.2", "libresolv.so.2", "libselinux.so.1", "libsemanage.so.2", "libsepol.so.2", "libsmartcols.so.1.1.0", "libstdc++.so.6.0.30", "libsystemd.so.0.35.0", "libtasn1.so.6.6.3", "libtinfo.so.6.4", "libudev.so.1.7.5", "libunistring.so.2.2.0", "libuuid.so.1.3.0", "libxxhash.so.0.8.1", "libz.so.1.2.13", "libzstd.so.1.5.4"];

export function debianRoot(codename: "bookworm" | "noble"): FileDef[] {
  const next = rng(`deb-${codename}`);
  const sizeOf = (lib: string) => (lib.startsWith("libc.so") ? 1_922_136 : lib.startsWith("libstdc++") ? 2_190_440 : lib.startsWith("libapt-pkg") ? 1_888_376 : lib.startsWith("libgnutls") ? 2_029_872 : Math.round(30_000 + 700_000 * next() ** 2));
  return [
    ...["bin", "boot", "dev", "etc", "home", "lib", "lib64", "media", "mnt", "opt", "proc", "root", "run", "sbin", "srv", "sys", "tmp", "usr", "var"].map((p) =>
      ["bin", "lib", "lib64", "sbin"].includes(p) ? l(`/${p}`, `usr/${p}`) : d(`/${p}`, p === "tmp" ? { mode: 0o1777 } : p === "root" ? { mode: 0o700 } : {}),
    ),
    f("/etc/adduser.conf", 3_040),
    f("/etc/apt/apt.conf.d/docker-clean", 1_050),
    f("/etc/apt/sources.list.d/debian.sources", 430),
    f("/etc/bash.bashrc", 1_994),
    f("/etc/debian_version", 5),
    f("/etc/deluser.conf", 604),
    f("/etc/dpkg/dpkg.cfg", 446),
    f("/etc/environment", 0),
    f("/etc/group", 446),
    f("/etc/gshadow", 374, 0o640),
    f("/etc/host.conf", 9),
    f("/etc/hostname", 13),
    f("/etc/issue", 27),
    f("/etc/ld.so.cache", 7_843),
    f("/etc/ld.so.conf", 34),
    f("/etc/login.defs", 12_569),
    f("/etc/nsswitch.conf", 494),
    l("/etc/os-release", "../usr/lib/os-release"),
    f("/etc/pam.conf", 552),
    f("/etc/passwd", 922),
    f("/etc/profile", 769),
    f("/etc/shadow", 501, 0o640),
    f("/etc/shells", 168),
    f("/etc/skel/.bashrc", 3_526),
    f("/etc/skel/.profile", 807),
    ...DEB_BINS.map((b) => x(`/usr/bin/${b}`, b === "bash" ? 1_265_648 : b === "perl" ? 3_904_064 : b === "apt-get" ? 52_216 : Math.round(20_000 + 140_000 * next() ** 2))),
    l("/usr/bin/sh", "dash"),
    ...DEB_LIBS.map((lib) => x(`/usr/lib/x86_64-linux-gnu/${lib}`, sizeOf(lib))),
    x("/usr/lib/x86_64-linux-gnu/ld-linux-x86-64.so.2", 210_968),
    f("/usr/lib/os-release", codename === "noble" ? 386 : 267),
    ...spread(`${codename}-perl`, ["Carp.pm", "Exporter.pm", "File/Spec.pm", "File/Temp.pm", "Getopt/Long.pm", "IO/Handle.pm", "List/Util.pm", "POSIX.pm", "Scalar/Util.pm", "Text/ParseWords.pm", "strict.pm", "warnings.pm"].map((m) => `/usr/share/perl/5.36.0/${m}`), 2_000, 60_000),
    ...spread(`${codename}-doc`, ["apt", "bash", "coreutils", "dash", "debconf", "dpkg", "findutils", "gpgv", "grep", "gzip", "hostname", "libc6", "login", "mount", "ncurses-base", "perl-base", "sed", "tar", "tzdata", "zlib1g"].map((p) => `/usr/share/doc/${p}/copyright`), 1_000, 18_000),
    ...spread(`${codename}-locale`, ["locale.alias", "i18n/SUPPORTED"].map((p) => `/usr/share/locale/${p}`), 2_000, 9_000),
    f("/var/lib/dpkg/status", 72_118),
    f("/var/lib/dpkg/available", 0),
    d("/var/cache/apt"),
    d("/var/lib/apt/lists"),
    d("/var/log/apt"),
    f("/var/log/dpkg.log", 0),
    d("/var/tmp", { mode: 0o1777 }),
  ];
}

const NPM_DEPS = ["@isaacs/cliui", "@npmcli/agent", "@npmcli/arborist", "@npmcli/config", "@npmcli/fs", "@npmcli/git", "@npmcli/map-workspaces", "@npmcli/package-json", "@npmcli/promise-spawn", "@npmcli/run-script", "abbrev", "agent-base", "aproba", "archy", "cacache", "chalk", "ci-info", "cidr-regex", "cli-columns", "cross-spawn", "debug", "diff", "glob", "graceful-fs", "hosted-git-info", "http-proxy-agent", "https-proxy-agent", "ini", "init-package-json", "is-cidr", "json-parse-even-better-errors", "libnpmaccess", "libnpmdiff", "libnpmexec", "libnpmfund", "libnpmpack", "libnpmpublish", "libnpmsearch", "libnpmteam", "libnpmversion", "make-fetch-happen", "minimatch", "minipass", "minipass-pipeline", "ms", "node-gyp", "nopt", "normalize-package-data", "npm-audit-report", "npm-install-checks", "npm-package-arg", "npm-pick-manifest", "npm-profile", "npm-registry-fetch", "npm-user-validate", "p-map", "pacote", "parse-conflict-json", "proc-log", "qrcode-terminal", "read", "semver", "spdx-expression-parse", "ssri", "supports-color", "tar", "text-table", "tiny-relative-date", "treeverse", "validate-npm-package-name", "which", "write-file-atomic"];
const NPM_COMMANDS = ["access", "adduser", "audit", "cache", "ci", "completion", "config", "dedupe", "deprecate", "diff", "dist-tag", "docs", "doctor", "edit", "exec", "explain", "find-dupes", "fund", "help", "init", "install", "link", "login", "logout", "ls", "org", "outdated", "owner", "pack", "ping", "pkg", "prefix", "profile", "prune", "publish", "query", "rebuild", "repo", "restart", "root", "run-script", "search", "shrinkwrap", "star", "stars", "start", "stop", "team", "test", "token", "uninstall", "unpublish", "update", "version", "view", "whoami"];
const NODE_HEADERS = ["common.gypi", "config.gypi", "js_native_api.h", "js_native_api_types.h", "node.h", "node_api.h", "node_api_types.h", "node_buffer.h", "node_object_wrap.h", "node_version.h", "uv.h", "v8-array-buffer.h", "v8-context.h", "v8-function.h", "v8-isolate.h", "v8-local-handle.h", "v8-object.h", "v8-platform.h", "v8-primitive.h", "v8-value.h", "v8.h", "v8config.h", "zconf.h", "zlib.h"];

function nodePackage(base: string, name: string, seed: string, owner?: Partial<FileDef>): FileDef[] {
  const next = rng(seed + name);
  const root = `${base}/${name}`;
  const files = [`${root}/package.json`, `${root}/LICENSE`, `${root}/README.md`, `${root}/lib/index.js`];
  const extra = Math.floor(next() * 5);
  for (let i = 0; i < extra; i++) files.push(`${root}/lib/${["util", "errors", "parse", "stream", "types", "options", "cache"][i]}.js`);
  if (next() > 0.6) files.push(`${root}/index.d.ts`);
  return files.map((p) => f(p, p.endsWith("LICENSE") ? 1_075 : Math.round(300 + 24_000 * next() ** 2), 0o644, owner ?? {}));
}

const NODE_VERSION = "22.21.1";

export function nodeRuntime(): FileDef[] {
  return [
    x("/usr/local/bin/node", 119_476_240),
    l("/usr/local/bin/npm", "../lib/node_modules/npm/bin/npm-cli.js"),
    l("/usr/local/bin/npx", "../lib/node_modules/npm/bin/npx-cli.js"),
    l("/usr/local/bin/corepack", "../lib/node_modules/corepack/dist/corepack.js"),
    ...spread("node-h", NODE_HEADERS.map((h) => `/usr/local/include/node/${h}`), 2_000, 180_000),
    f("/usr/local/lib/node_modules/npm/package.json", 6_214),
    f("/usr/local/lib/node_modules/npm/README.md", 5_102),
    f("/usr/local/lib/node_modules/npm/LICENSE", 9_437),
    f("/usr/local/lib/node_modules/npm/index.js", 54),
    x("/usr/local/lib/node_modules/npm/bin/npm-cli.js", 54),
    x("/usr/local/lib/node_modules/npm/bin/npx-cli.js", 4_112),
    f("/usr/local/lib/node_modules/npm/lib/cli.js", 407),
    f("/usr/local/lib/node_modules/npm/lib/npm.js", 14_903),
    ...spread("npm-cmd", NPM_COMMANDS.map((c) => `/usr/local/lib/node_modules/npm/lib/commands/${c}.js`), 800, 16_000),
    ...spread("npm-docs", NPM_COMMANDS.slice(0, 24).map((c) => `/usr/local/lib/node_modules/npm/docs/content/commands/npm-${c}.md`), 1_500, 12_000),
    ...spread("npm-man", NPM_COMMANDS.slice(0, 24).map((c) => `/usr/local/lib/node_modules/npm/man/man1/npm-${c}.1`), 1_500, 12_000),
    ...NPM_DEPS.flatMap((p) => nodePackage("/usr/local/lib/node_modules/npm/node_modules", p, "npm")),
    f("/usr/local/lib/node_modules/corepack/package.json", 2_960),
    f("/usr/local/lib/node_modules/corepack/dist/corepack.js", 117, 0o755),
    f("/usr/local/lib/node_modules/corepack/dist/lib/corepack.cjs", 2_313_904),
    f("/usr/local/share/doc/node/gdbinit", 2_581),
    f("/usr/local/share/doc/node/lldb_commands.py", 1_924),
    f("/usr/local/share/man/man1/node.1", 22_401),
    x("/usr/lib/libstdc++.so.6.0.33", 2_577_976),
    l("/usr/lib/libstdc++.so.6", "libstdc++.so.6.0.33"),
    x("/usr/lib/libgcc_s.so.1", 145_008),
    f("/etc/group", 712),
    f("/etc/passwd", 1_210),
    f("/etc/shadow", 437, 0o640, { gid: 42 }),
    d("/home/node", { uid: 1000, gid: 1000 }),
    f("/lib/apk/db/installed", 26_740),
    f("/etc/apk/world", 82),
    // As in the real node:22-alpine: the package index stays behind in the apk cache.
    f("/var/cache/apk/APKINDEX.6473a856.tar.gz", 2_513_399),
    f("/var/cache/apk/APKINDEX.65472242.tar.gz", 538_893),
  ];
}

const YARN = (): FileDef[] => [
  x("/opt/yarn-v1.22.22/bin/yarn", 1_015),
  x("/opt/yarn-v1.22.22/bin/yarn.js", 1_244),
  x("/opt/yarn-v1.22.22/bin/yarnpkg", 42),
  f("/opt/yarn-v1.22.22/lib/cli.js", 5_335_284),
  f("/opt/yarn-v1.22.22/lib/v8-compile-cache.js", 9_885),
  f("/opt/yarn-v1.22.22/package.json", 151),
  f("/opt/yarn-v1.22.22/LICENSE", 1_324),
  f("/opt/yarn-v1.22.22/README.md", 3_111),
  l("/usr/local/bin/yarn", "/opt/yarn-v1.22.22/bin/yarn"),
  l("/usr/local/bin/yarnpkg", "/opt/yarn-v1.22.22/bin/yarnpkg"),
];

const API_DEPS = ["accepts", "body-parser", "bytes", "content-type", "cookie", "cors", "debug", "depd", "dotenv", "etag", "express", "fast-json-stringify", "finalhandler", "helmet", "http-errors", "ioredis", "jsonwebtoken", "lodash.merge", "mime-types", "ms", "on-finished", "path-to-regexp", "pg", "pg-pool", "pg-protocol", "pino", "pino-http", "pino-std-serializers", "qs", "raw-body", "redis-errors", "safe-buffer", "send", "serve-static", "sonic-boom", "statuses", "type-is", "uuid", "vary", "zod"];
const API_SOURCES = ["server.js", "app.js", "config.js", "db.js", "cache.js", "routes/products.js", "routes/cart.js", "routes/checkout.js", "routes/orders.js", "routes/health.js", "middleware/auth.js", "middleware/errors.js", "middleware/logging.js", "lib/money.js", "lib/pagination.js"];

const APP_OWNER = { uid: 1000, gid: 1000 };

function shopApiFiles() {
  const next = rng("api-src");
  return API_SOURCES.flatMap((s) => {
    const size = Math.round(900 + 7_000 * next());
    return [f(`/app/dist/${s}`, size, 0o644, APP_OWNER), f(`/app/dist/${s}.map`, size * 2, 0o644, APP_OWNER)];
  });
}

const PY_VERSION = "3.12.12";
const PY_STDLIB = ["__future__", "_collections_abc", "_pydecimal", "abc", "argparse", "ast", "asyncio/__init__", "asyncio/base_events", "asyncio/events", "asyncio/streams", "asyncio/tasks", "base64", "bisect", "calendar", "collections/__init__", "concurrent/futures/thread", "contextlib", "copy", "csv", "dataclasses", "datetime", "decimal", "difflib", "email/message", "email/parser", "enum", "functools", "gettext", "glob", "gzip", "hashlib", "heapq", "hmac", "html/parser", "http/client", "http/server", "importlib/__init__", "importlib/metadata/__init__", "inspect", "io", "ipaddress", "json/__init__", "json/decoder", "json/encoder", "logging/__init__", "logging/handlers", "lzma", "mimetypes", "multiprocessing/pool", "operator", "os", "pathlib", "pickle", "platform", "pprint", "queue", "random", "re/__init__", "selectors", "shlex", "shutil", "signal", "socket", "sqlite3/__init__", "ssl", "statistics", "string", "struct", "subprocess", "tempfile", "textwrap", "threading", "tokenize", "traceback", "typing", "unittest/case", "urllib/parse", "urllib/request", "uuid", "warnings", "weakref", "xml/etree/ElementTree", "zipfile/__init__", "zoneinfo/_zoneinfo"];
const PY_SO = ["_asyncio", "_bz2", "_ctypes", "_decimal", "_hashlib", "_json", "_lzma", "_multiprocessing", "_pickle", "_queue", "_sqlite3", "_ssl", "_socket", "_struct", "_uuid", "_zoneinfo", "array", "binascii", "math", "mmap", "pyexpat", "select", "unicodedata", "zlib"];
const WORKER_DEPS: [string, number][] = [["anyio", 420_000], ["certifi", 290_000], ["h11", 210_000], ["httpcore", 380_000], ["httpx", 690_000], ["idna", 320_000], ["kombu", 1_900_000], ["psycopg", 1_400_000], ["psycopg_binary", 8_300_000], ["psycopg_pool", 160_000], ["pydantic", 3_100_000], ["pydantic_core", 5_900_000], ["redis", 2_800_000], ["sniffio", 18_000], ["structlog", 520_000], ["tenacity", 140_000], ["typing_extensions", 160_000]];
const WORKER_SOURCES = ["__init__.py", "__main__.py", "settings.py", "db.py", "queue.py", "jobs/__init__.py", "jobs/orders.py", "jobs/emails.py", "jobs/inventory.py", "jobs/reports.py"];

function pythonRuntime(): FileDef[] {
  const lib = "/usr/local/lib/python3.12";
  return [
    x("/usr/local/bin/python3.12", 14_416),
    l("/usr/local/bin/python3", "python3.12"),
    x("/usr/local/bin/pip3.12", 228),
    l("/usr/local/bin/pip3", "pip3.12"),
    x("/usr/local/bin/pydoc3.12", 85),
    x("/usr/local/lib/libpython3.12.so.1.0", 25_216_472),
    ...spread("py-std", PY_STDLIB.map((m) => `${lib}/${m}.py`), 2_000, 120_000),
    ...spread("py-pyc", PY_STDLIB.map((m) => `${lib}/${m.includes("/") ? m.replace(/\/([^/]+)$/, "/__pycache__/$1") : `__pycache__/${m}`}.cpython-312.pyc`), 1_500, 90_000),
    ...spread("py-so", PY_SO.map((m) => `${lib}/lib-dynload/${m}.cpython-312-x86_64-linux-gnu.so`), 20_000, 900_000, 0o755),
    ...spread("pip", ["__init__.py", "__main__.py", "_internal/cli/main.py", "_internal/commands/install.py", "_internal/network/session.py", "_internal/req/req_install.py", "_internal/resolution/resolvelib/resolver.py", "_vendor/rich/console.py", "_vendor/urllib3/connectionpool.py"].map((m) => `${lib}/site-packages/pip/${m}`), 3_000, 90_000),
    f(`${lib}/site-packages/pip-25.0.1.dist-info/METADATA`, 3_646),
    f(`${lib}/site-packages/pip-25.0.1.dist-info/RECORD`, 66_219),
    f(`${lib}/LICENSE.txt`, 13_809),
    f(`${lib}/os.py`, 39_786),
  ];
}

const DOTNET_LIBS = ["System.Private.CoreLib", "System.Runtime", "System.Collections", "System.Linq", "System.Net.Http", "System.Net.Sockets", "System.Text.Json", "System.Text.RegularExpressions", "System.Threading", "System.Memory", "System.Console", "System.IO.Pipelines", "System.Security.Cryptography", "System.Diagnostics.DiagnosticSource", "System.Private.Uri", "System.Private.Xml", "System.Reflection.Metadata", "System.ComponentModel.Annotations", "Microsoft.Win32.Primitives", "netstandard"];
const ASPNET_LIBS = ["Microsoft.AspNetCore", "Microsoft.AspNetCore.Components", "Microsoft.AspNetCore.Components.Server", "Microsoft.AspNetCore.Components.Web", "Microsoft.AspNetCore.Hosting", "Microsoft.AspNetCore.Http", "Microsoft.AspNetCore.Routing", "Microsoft.AspNetCore.Server.Kestrel.Core", "Microsoft.AspNetCore.Authentication.Cookies", "Microsoft.AspNetCore.SignalR.Core", "Microsoft.Extensions.Hosting", "Microsoft.Extensions.Logging", "Microsoft.Extensions.Options", "Microsoft.Extensions.DependencyInjection"];
const DASHBOARD_LIBS = ["Aspire.Dashboard", "Microsoft.FluentUI.AspNetCore.Components", "Microsoft.FluentUI.AspNetCore.Components.Icons", "Grpc.AspNetCore.Server", "Grpc.Core.Api", "Google.Protobuf", "OpenTelemetry.Proto", "Humanizer", "Markdig", "Microsoft.Extensions.ServiceDiscovery"];

// ───────────── Images ─────────────

const base = (instruction: string, files: FileDef[]): StepDef => ({ instruction, files });
const cfg = (instruction: string): StepDef => ({ instruction });

const alpineSteps = (): StepDef[] => [base("ADD alpine-minirootfs-3.22.2-x86_64.tar.gz / # buildkit", alpineRoot()), cfg('CMD ["/bin/sh"]')];

const nodeSteps = (): StepDef[] => [
  ...alpineSteps(),
  cfg(`ENV NODE_VERSION=${NODE_VERSION}`),
  base(`RUN addgroup -g 1000 node && adduser -u 1000 -G node -s /bin/sh -D node && apk add --no-cache libstdc++ && ARCH=x64 && curl -fsSLO --compressed "https://unofficial-builds.nodejs.org/download/release/v$NODE_VERSION/node-v$NODE_VERSION-linux-$ARCH-musl.tar.xz" && tar -xJf "node-v$NODE_VERSION-linux-$ARCH-musl.tar.xz" -C /usr/local --strip-components=1 --no-same-owner && ln -s /usr/local/bin/node /usr/local/bin/nodejs # buildkit`, nodeRuntime()),
  cfg("ENV YARN_VERSION=1.22.22"),
  base('RUN apk add --no-cache --virtual .build-deps-yarn curl gnupg tar && curl -fsSLO --compressed "https://yarnpkg.com/downloads/$YARN_VERSION/yarn-v$YARN_VERSION.tar.gz" && tar -xzf yarn-v$YARN_VERSION.tar.gz -C /opt/ && ln -s /opt/yarn-v$YARN_VERSION/bin/yarn /usr/local/bin/yarn && apk del .build-deps-yarn # buildkit', YARN()),
  base("COPY docker-entrypoint.sh /usr/local/bin/ # buildkit", [x("/usr/local/bin/docker-entrypoint.sh", 388)]),
  cfg('ENTRYPOINT ["docker-entrypoint.sh"]'),
  cfg('CMD ["node"]'),
];

const pythonSteps = (): StepDef[] => [
  base("# debian.sh --arch 'amd64' out/ 'bookworm' '@1764547200'", debianRoot("bookworm")),
  cfg("ENV PATH=/usr/local/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"),
  cfg("ENV LANG=C.UTF-8"),
  base("RUN set -eux; apt-get update; apt-get install -y --no-install-recommends ca-certificates netbase tzdata; rm -rf /var/lib/apt/lists/* # buildkit", [
    ...spread("tz", ["Africa/Cairo", "America/Chicago", "America/Los_Angeles", "America/New_York", "America/Sao_Paulo", "Asia/Kolkata", "Asia/Tokyo", "Australia/Sydney", "Europe/Berlin", "Europe/London", "Europe/Paris", "Pacific/Auckland", "UTC"].map((z) => `/usr/share/zoneinfo/${z}`), 114, 2_800),
    f("/usr/share/zoneinfo/tzdata.zi", 107_150),
    f("/etc/ssl/certs/ca-certificates.crt", 213_777),
    f("/etc/services", 12_813),
    f("/etc/protocols", 2_932),
    f("/var/lib/dpkg/status", 79_455),
  ]),
  cfg("ENV GPG_KEY=7169605F62C751356D054A26A821E680E5FA6305"),
  cfg(`ENV PYTHON_VERSION=${PY_VERSION}`),
  cfg("ENV PYTHON_SHA256=fb85a13414b028c49ba18bbd523c2d055a30b56b18b92ce454ea2c51edc656c4"),
  base('RUN set -eux; savedAptMark="$(apt-mark showmanual)"; apt-get update; apt-get install -y --no-install-recommends dpkg-dev gcc gnupg libbz2-dev libffi-dev liblzma-dev libsqlite3-dev libssl-dev make zlib1g-dev; wget -O python.tar.xz "https://www.python.org/ftp/python/${PYTHON_VERSION%%[a-z]*}/Python-$PYTHON_VERSION.tar.xz"; ./configure --enable-optimizations --enable-shared; make -j "$nproc"; make install; python3 --version # buildkit', pythonRuntime()),
  base('RUN set -eux; for src in idle3 pip3 pydoc3 python3 python3-config; do dst="$(echo "$src" | tr -d 3)"; [ -s "/usr/local/bin/$src" ]; [ ! -e "/usr/local/bin/$dst" ]; ln -svT "$src" "/usr/local/bin/$dst"; done # buildkit', [l("/usr/local/bin/python", "python3"), l("/usr/local/bin/pip", "pip3"), l("/usr/local/bin/pydoc", "pydoc3"), l("/usr/local/bin/idle", "idle3")]),
  cfg('CMD ["python3"]'),
];

const PG_BINS: [string, number][] = [["postgres", 9_784_104], ["pg_ctl", 98_312], ["initdb", 176_456], ["psql", 742_224], ["pg_dump", 449_976], ["pg_dumpall", 141_064], ["pg_restore", 213_272], ["pg_basebackup", 158_480], ["pg_isready", 46_600], ["pg_upgrade", 182_648], ["createdb", 54_664], ["dropdb", 50_544], ["vacuumdb", 75_304], ["reindexdb", 67_096]];
const PG_LIBS = ["plpgsql", "pgcrypto", "pg_stat_statements", "hstore", "uuid-ossp", "citext", "pg_trgm", "btree_gin", "btree_gist", "postgres_fdw", "dblink", "fuzzystrmatch", "unaccent", "tablefunc", "pgoutput", "dict_snowball", "libpqwalreceiver", "auto_explain", "amcheck", "pg_buffercache", "pg_prewarm", "pgstattuple", "seg", "cube", "earthdistance", "intarray", "isn", "lo", "ltree", "tsm_system_rows"];

const IMAGES: ImageDef[] = [
  {
    repository: "shop-api",
    tag: "latest",
    seed: "shop-api",
    createdAgo: 3 * HOUR + 12 * MIN,
    registry: false,
    steps: [
      ...nodeSteps(),
      base("RUN /bin/sh -c apk add --no-cache tini # buildkit", [x("/sbin/tini", 38_120), f("/etc/apk/world", 87), f("/lib/apk/db/installed", 27_102)]),
      base("WORKDIR /app", [d("/app")]),
      cfg("ENV NODE_ENV=production"),
      base("COPY package.json package-lock.json ./ # buildkit", [f("/app/package.json", 1_412), f("/app/package-lock.json", 98_311)]),
      base("RUN /bin/sh -c npm ci --omit=dev && npm cache clean --force && rm -rf /usr/local/lib/node_modules/npm /usr/local/bin/npm /usr/local/bin/npx # buildkit", [
        ...API_DEPS.flatMap((p) => nodePackage("/app/node_modules", p, "api")),
        f("/app/node_modules/.package-lock.json", 61_027),
        gone("/usr/local/lib/node_modules/npm", "dir"),
        gone("/usr/local/bin/npm", "symlink"),
        gone("/usr/local/bin/npx", "symlink"),
      ]),
      base("COPY --chown=node:node dist ./dist # buildkit", shopApiFiles()),
      cfg("USER node"),
      cfg("EXPOSE map[3000/tcp:{}]"),
      cfg('HEALTHCHECK &{["CMD" "wget" "-qO-" "http://localhost:3000/health"] "10s" "3s" "5s" "0s" \'\\x03\'}'),
      cfg('ENTRYPOINT ["/sbin/tini" "--"]'),
      cfg('CMD ["node" "dist/server.js"]'),
    ],
    config: {
      env: ["PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin", `NODE_VERSION=${NODE_VERSION}`, "YARN_VERSION=1.22.22", "NODE_ENV=production"],
      cmd: ["node", "dist/server.js"],
      entrypoint: ["/sbin/tini", "--"],
      workdir: "/app",
      user: "node",
      exposed: ["3000/tcp"],
      volumes: [],
      healthcheck: ["CMD", "wget", "-qO-", "http://localhost:3000/health"],
      labels: {
        "org.opencontainers.image.title": "shop-api",
        "org.opencontainers.image.description": "Storefront API: products, carts and checkout for the shop app.",
        "org.opencontainers.image.version": "2.4.0",
        "org.opencontainers.image.source": "https://github.com/contoso/shop",
        "org.opencontainers.image.revision": hex("api-rev", 40),
        "org.opencontainers.image.base.name": `docker.io/library/node:22-alpine`,
        "org.opencontainers.image.licenses": "MIT",
        "com.docker.compose.project": "shop",
        "com.docker.compose.service": "api",
      },
    },
  },
  {
    repository: "shop-worker",
    tag: "latest",
    seed: "shop-worker",
    createdAgo: 3 * HOUR + 9 * MIN,
    registry: false,
    steps: [
      ...pythonSteps(),
      base("WORKDIR /srv/worker", [d("/srv/worker")]),
      cfg("ENV PYTHONDONTWRITEBYTECODE=1 PYTHONUNBUFFERED=1"),
      base("COPY requirements.txt . # buildkit", [f("/srv/worker/requirements.txt", 244)]),
      base("RUN /bin/sh -c pip install --no-cache-dir -r requirements.txt # buildkit", WORKER_DEPS.flatMap(([p, size]) => {
        const next = rng(`pip-${p}`);
        const parts = ["__init__.py", "_compat.py", "client.py", "exceptions.py", "py.typed"];
        const so = p.endsWith("_core") || p.endsWith("_binary") ? [x(`/usr/local/lib/python3.12/site-packages/${p}/_${p.replace("_binary", "")}.cpython-312-x86_64-linux-gnu.so`, Math.round(size * 0.8))] : [];
        return [...so, ...parts.map((m) => f(`/usr/local/lib/python3.12/site-packages/${p}/${m}`, Math.round((size * (so.length ? 0.2 : 1)) / parts.length * (0.5 + next())))), f(`/usr/local/lib/python3.12/site-packages/${p}-1.0.dist-info/METADATA`, 3_000)];
      })),
      base("RUN /bin/sh -c useradd --uid 1001 --create-home worker # buildkit", [f("/etc/passwd", 970), f("/etc/group", 461), f("/etc/shadow", 528, 0o640), d("/home/worker", { uid: 1001, gid: 1001 }), f("/home/worker/.bashrc", 3_526, 0o644, { uid: 1001, gid: 1001 })]),
      base("COPY --chown=worker worker ./worker # buildkit", spread("worker-src", WORKER_SOURCES.map((s) => `/srv/worker/worker/${s}`), 300, 9_000, 0o644, { uid: 1001, gid: 1001 })),
      cfg("USER worker"),
      cfg('CMD ["python" "-m" "worker"]'),
    ],
    config: {
      env: ["PATH=/usr/local/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin", "LANG=C.UTF-8", `PYTHON_VERSION=${PY_VERSION}`, "PYTHONDONTWRITEBYTECODE=1", "PYTHONUNBUFFERED=1"],
      cmd: ["python", "-m", "worker"],
      entrypoint: null,
      workdir: "/srv/worker",
      user: "worker",
      exposed: [],
      volumes: [],
      labels: {
        "org.opencontainers.image.title": "shop-worker",
        "org.opencontainers.image.description": "Background jobs for the shop: order fulfilment, emails and inventory sync.",
        "org.opencontainers.image.version": "2.4.0",
        "org.opencontainers.image.source": "https://github.com/contoso/shop",
        "org.opencontainers.image.base.name": "docker.io/library/python:3.12-slim",
        "com.docker.compose.project": "shop",
        "com.docker.compose.service": "worker",
      },
    },
  },
  {
    repository: "nginx",
    tag: "1.29-alpine",
    seed: "nginx",
    createdAgo: 19 * DAY,
    registry: true,
    steps: [
      ...alpineSteps(),
      cfg("LABEL maintainer=NGINX Docker Maintainers <docker-maint@nginx.com>"),
      cfg("ENV NGINX_VERSION=1.29.3"),
      cfg("ENV PKG_RELEASE=1"),
      cfg("ENV DYNPKG_RELEASE=1"),
      base('RUN set -x && addgroup -g 101 -S nginx && adduser -S -D -H -u 101 -h /var/cache/nginx -s /sbin/nologin -G nginx -g nginx nginx && apkArch="$(cat /etc/apk/arch)" && nginxPackages="nginx=${NGINX_VERSION}-r${PKG_RELEASE}" && apk add -X "https://nginx.org/packages/mainline/alpine/v$(egrep -o \'^[0-9]+\\.[0-9]+\' /etc/alpine-release)/main" --no-cache $nginxPackages && apk add --no-cache tzdata curl ca-certificates && ln -sf /dev/stdout /var/log/nginx/access.log && ln -sf /dev/stderr /var/log/nginx/error.log # buildkit', [
        x("/usr/sbin/nginx", 1_461_848),
        x("/usr/sbin/nginx-debug", 1_563_384),
        f("/etc/nginx/nginx.conf", 644),
        f("/etc/nginx/mime.types", 5_349),
        f("/etc/nginx/conf.d/default.conf", 1_093),
        f("/etc/nginx/fastcgi_params", 1_007),
        f("/etc/nginx/scgi_params", 636),
        f("/etc/nginx/uwsgi_params", 664),
        l("/etc/nginx/modules", "/usr/lib/nginx/modules"),
        ...spread("ngx-mod", ["ngx_http_geoip_module", "ngx_http_image_filter_module", "ngx_http_js_module", "ngx_http_xslt_filter_module", "ngx_stream_geoip_module", "ngx_stream_js_module"].map((m) => `/usr/lib/nginx/modules/${m}.so`), 30_000, 1_900_000, 0o755),
        ...spread("ngx-lib", ["libpcre2-8.so.0.14.0", "libcurl.so.4.8.0", "libnghttp2.so.14.28.3", "libbrotlidec.so.1.1.0", "libbrotlicommon.so.1.1.0", "libzstd.so.1.5.7", "libidn2.so.0.4.0", "libpsl.so.5.3.5", "libcares.so.2.19.4", "libxml2.so.2.13.8", "libxslt.so.1.1.43", "libgd.so.3.0.11", "libjpeg.so.8.3.2", "libpng16.so.16.47.0", "libwebp.so.7.1.10", "libtiff.so.6.1.0", "libfreetype.so.6.20.2", "libavif.so.16.3.0", "libaom.so.3.12.1", "libdav1d.so.7.0.0"].map((m) => `/usr/lib/${m}`), 60_000, 4_900_000, 0o755),
        x("/usr/bin/curl", 260_744),
        ...spread("tz", ["America/New_York", "Europe/London", "Asia/Tokyo", "UTC"].map((z) => `/usr/share/zoneinfo/${z}`), 114, 3_600),
        f("/usr/share/nginx/html/index.html", 615),
        f("/usr/share/nginx/html/50x.html", 497),
        d("/var/cache/nginx", { uid: 101, gid: 101 }),
        l("/var/log/nginx/access.log", "/dev/stdout"),
        l("/var/log/nginx/error.log", "/dev/stderr"),
        f("/etc/passwd", 1_221),
        f("/etc/group", 720),
        f("/lib/apk/db/installed", 61_820),
        f("/etc/apk/world", 102),
      ]),
      base("COPY docker-entrypoint.sh / # buildkit", [x("/docker-entrypoint.sh", 1_620)]),
      base("COPY 10-listen-on-ipv6-by-default.sh /docker-entrypoint.d # buildkit", [x("/docker-entrypoint.d/10-listen-on-ipv6-by-default.sh", 2_125)]),
      base("COPY 15-local-resolvers.envsh /docker-entrypoint.d # buildkit", [x("/docker-entrypoint.d/15-local-resolvers.envsh", 389)]),
      base("COPY 20-envsubst-on-templates.sh /docker-entrypoint.d # buildkit", [x("/docker-entrypoint.d/20-envsubst-on-templates.sh", 3_018)]),
      base("COPY 30-tune-worker-processes.sh /docker-entrypoint.d # buildkit", [x("/docker-entrypoint.d/30-tune-worker-processes.sh", 4_620)]),
      cfg('ENTRYPOINT ["/docker-entrypoint.sh"]'),
      cfg("EXPOSE map[80/tcp:{}]"),
      cfg("STOPSIGNAL SIGQUIT"),
      cfg('CMD ["nginx" "-g" "daemon off;"]'),
    ],
    config: {
      env: ["PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin", "NGINX_VERSION=1.29.3", "PKG_RELEASE=1", "DYNPKG_RELEASE=1", "NJS_VERSION=0.9.4", "NJS_RELEASE=1"],
      cmd: ["nginx", "-g", "daemon off;"],
      entrypoint: ["/docker-entrypoint.sh"],
      workdir: "/",
      user: "",
      exposed: ["80/tcp"],
      volumes: [],
      labels: { maintainer: "NGINX Docker Maintainers <docker-maint@nginx.com>" },
    },
  },
  {
    repository: "node",
    tag: "22-alpine",
    seed: "node",
    createdAgo: 12 * DAY,
    registry: true,
    steps: nodeSteps(),
    config: {
      env: ["PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin", `NODE_VERSION=${NODE_VERSION}`, "YARN_VERSION=1.22.22"],
      cmd: ["node"],
      entrypoint: ["docker-entrypoint.sh"],
      workdir: "/",
      user: "",
      exposed: [],
      volumes: [],
      labels: {},
    },
  },
  {
    repository: "python",
    tag: "3.12-slim",
    seed: "python",
    createdAgo: 16 * DAY,
    registry: true,
    steps: pythonSteps(),
    config: {
      env: ["PATH=/usr/local/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin", "LANG=C.UTF-8", "GPG_KEY=7169605F62C751356D054A26A821E680E5FA6305", `PYTHON_VERSION=${PY_VERSION}`],
      cmd: ["python3"],
      entrypoint: null,
      workdir: "/",
      user: "",
      exposed: [],
      volumes: [],
      labels: {},
    },
  },
  {
    repository: "postgres",
    tag: "17-alpine",
    seed: "postgres",
    createdAgo: 9 * DAY,
    registry: true,
    steps: [
      ...alpineSteps(),
      base("RUN set -eux; addgroup -g 70 -S postgres; adduser -u 70 -S -D -G postgres -H -h /var/lib/postgresql -s /bin/sh postgres; install --verbose --directory --owner postgres --group postgres --mode 1777 /var/lib/postgresql # buildkit", [f("/etc/passwd", 1_239), f("/etc/group", 714), d("/var/lib/postgresql", { uid: 70, gid: 70, mode: 0o1777 })]),
      cfg("ENV GOSU_VERSION=1.19"),
      base('RUN set -eux; apk add --no-cache --virtual .gosu-deps ca-certificates dpkg gnupg; dpkgArch="$(dpkg --print-architecture | awk -F- \'{ print $NF }\')"; wget -O /usr/local/bin/gosu "https://github.com/tianon/gosu/releases/download/$GOSU_VERSION/gosu-$dpkgArch"; chmod +x /usr/local/bin/gosu; gosu --version; gosu nobody true # buildkit', [x("/usr/local/bin/gosu", 2_293_760)]),
      cfg("ENV LANG=en_US.utf8"),
      base("RUN mkdir /docker-entrypoint-initdb.d # buildkit", [d("/docker-entrypoint-initdb.d")]),
      cfg("ENV PG_MAJOR=17"),
      cfg("ENV PG_VERSION=17.7"),
      cfg("ENV PG_SHA256=ef9e343302eccd33112f1b2f0247be493cb5768313adeb558b02de8797a2e9b5"),
      cfg("ENV DOCKER_PG_LLVM_DEPS=llvm19-dev clang19"),
      base('RUN set -eux; wget -O postgresql.tar.bz2 "https://ftp.postgresql.org/pub/source/v$PG_VERSION/postgresql-$PG_VERSION.tar.bz2"; apk add --no-cache --virtual .build-deps $DOCKER_PG_LLVM_DEPS bison coreutils dpkg-dev flex g++ gcc krb5-dev libc-dev libedit-dev libxml2-dev libxslt-dev linux-headers make openldap-dev openssl-dev perl-utils perl-ipc-run perl-dev python3-dev tcl-dev util-linux-dev zlib-dev icu-dev lz4-dev zstd-dev; ./configure --with-llvm --with-icu --with-lz4 --with-zstd --with-openssl --with-uuid=e2fs; make -j "$(nproc)" world-bin; make install-world-bin; apk del --no-network .build-deps; postgres --version # buildkit', [
        ...PG_BINS.map(([b, size]) => x(`/usr/local/bin/${b}`, size)),
        ...spread("pg-lib", PG_LIBS.map((m) => `/usr/local/lib/postgresql/${m}.so`), 18_000, 420_000, 0o755),
        x("/usr/local/lib/postgresql/llvmjit.so", 271_896),
        x("/usr/lib/libLLVM.so.19.1", 128_644_312),
        x("/usr/lib/libicudata.so.76.1", 31_860_160),
        x("/usr/lib/libicuuc.so.76.1", 2_187_640),
        x("/usr/lib/libicui18n.so.76.1", 3_623_808),
        x("/usr/lib/libxml2.so.2.13.8", 1_446_960),
        x("/usr/lib/libldap.so.2.0.200", 343_896),
        x("/usr/lib/libzstd.so.1.5.7", 657_256),
        x("/usr/lib/liblz4.so.1.10.0", 141_840),
        ...spread("pg-share", PG_LIBS.slice(0, 18).map((m) => `/usr/local/share/postgresql/extension/${m}--1.0.sql`), 900, 32_000),
        f("/usr/local/share/postgresql/postgresql.conf.sample", 30_712),
        f("/usr/local/share/postgresql/pg_hba.conf.sample", 5_711),
        f("/usr/local/share/postgresql/postgres.bki", 1_013_542),
        f("/usr/local/share/postgresql/information_schema.sql", 116_211),
        f("/lib/apk/db/installed", 86_310),
        f("/etc/apk/world", 190),
      ]),
      base("RUN set -eux; cp -v /usr/local/share/postgresql/postgresql.conf.sample /usr/local/share/postgresql/postgresql.conf.sample.orig; sed -ri \"s!^#?(listen_addresses)\\s*=\\s*\\S+.*!\\1 = '*'!\" /usr/local/share/postgresql/postgresql.conf.sample # buildkit", [f("/usr/local/share/postgresql/postgresql.conf.sample", 30_712), f("/usr/local/share/postgresql/postgresql.conf.sample.orig", 30_712)]),
      base("RUN install --verbose --directory --owner postgres --group postgres --mode 3777 /var/run/postgresql # buildkit", [d("/run/postgresql", { uid: 70, gid: 70, mode: 0o3777 })]),
      cfg("ENV PGDATA=/var/lib/postgresql/data"),
      base('RUN install --verbose --directory --owner postgres --group postgres --mode 1777 "$PGDATA" # buildkit', [d("/var/lib/postgresql/data", { uid: 70, gid: 70, mode: 0o1777 })]),
      cfg("VOLUME [/var/lib/postgresql/data]"),
      base("COPY docker-entrypoint.sh docker-ensure-initdb.sh /usr/local/bin/ # buildkit", [x("/usr/local/bin/docker-entrypoint.sh", 12_916), x("/usr/local/bin/docker-ensure-initdb.sh", 1_163)]),
      base("RUN ln -sT docker-ensure-initdb.sh /usr/local/bin/docker-enforce-initdb.sh # buildkit", [l("/usr/local/bin/docker-enforce-initdb.sh", "docker-ensure-initdb.sh")]),
      cfg('ENTRYPOINT ["docker-entrypoint.sh"]'),
      cfg("STOPSIGNAL SIGINT"),
      cfg("EXPOSE map[5432/tcp:{}]"),
      cfg('CMD ["postgres"]'),
    ],
    config: {
      env: ["PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin", "GOSU_VERSION=1.19", "LANG=en_US.utf8", "PG_MAJOR=17", "PG_VERSION=17.7", "PGDATA=/var/lib/postgresql/data"],
      cmd: ["postgres"],
      entrypoint: ["docker-entrypoint.sh"],
      workdir: "/",
      user: "",
      exposed: ["5432/tcp"],
      volumes: ["/var/lib/postgresql/data"],
      labels: {},
    },
  },
  {
    repository: "redis",
    tag: "8-alpine",
    seed: "redis",
    createdAgo: 11 * DAY,
    registry: true,
    steps: [
      ...alpineSteps(),
      base("RUN set -eux; addgroup -S -g 1000 redis && adduser -S -G redis -u 999 redis # buildkit", [f("/etc/passwd", 1_234), f("/etc/group", 714)]),
      base("RUN set -eux; apk add --no-cache tzdata setpriv # buildkit", [x("/bin/setpriv", 47_160), f("/lib/apk/db/installed", 26_110), ...spread("tz", ["America/New_York", "Europe/London", "UTC"].map((z) => `/usr/share/zoneinfo/${z}`), 114, 3_600)]),
      cfg("ENV REDIS_DOWNLOAD_URL=https://github.com/redis/redis/archive/refs/tags/8.2.3.tar.gz"),
      base("RUN set -eux; apk add --no-cache --virtual .build-deps coreutils dpkg-dev gcc g++ linux-headers make musl-dev openssl-dev clang llvm cmake python3 rust cargo; make -C /usr/src/redis -j \"$(nproc)\" all BUILD_WITH_MODULES=yes; make -C /usr/src/redis install; apk del --no-network .build-deps; redis-cli --version; redis-server --version # buildkit", [
        x("/usr/local/bin/redis-server", 15_810_120),
        x("/usr/local/bin/redis-cli", 7_906_712),
        x("/usr/local/bin/redis-benchmark", 7_214_400),
        l("/usr/local/bin/redis-check-aof", "redis-server"),
        l("/usr/local/bin/redis-check-rdb", "redis-server"),
        l("/usr/local/bin/redis-sentinel", "redis-server"),
        x("/usr/local/lib/redis/modules/redisbloom.so", 2_841_216),
        x("/usr/local/lib/redis/modules/redisearch.so", 14_215_480),
        x("/usr/local/lib/redis/modules/rejson.so", 4_604_352),
        x("/usr/local/lib/redis/modules/redistimeseries.so", 3_180_032),
        x("/usr/lib/libgomp.so.1.0.0", 303_584),
        x("/usr/lib/libstdc++.so.6.0.33", 2_577_976),
        x("/usr/lib/libgcc_s.so.1", 145_008),
      ]),
      base("RUN mkdir /data && chown redis:redis /data # buildkit", [d("/data", { uid: 999, gid: 1000 })]),
      cfg("VOLUME [/data]"),
      base("WORKDIR /data", []),
      base("COPY docker-entrypoint.sh /usr/local/bin/ # buildkit", [x("/usr/local/bin/docker-entrypoint.sh", 3_211)]),
      cfg('ENTRYPOINT ["docker-entrypoint.sh"]'),
      cfg("EXPOSE map[6379/tcp:{}]"),
      cfg('CMD ["redis-server"]'),
    ],
    config: {
      env: ["PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin", "REDIS_DOWNLOAD_URL=https://github.com/redis/redis/archive/refs/tags/8.2.3.tar.gz"],
      cmd: ["redis-server"],
      entrypoint: ["docker-entrypoint.sh"],
      workdir: "/data",
      user: "",
      exposed: ["6379/tcp"],
      volumes: ["/data"],
      labels: {},
    },
  },
  {
    repository: "mcr.microsoft.com/aspire/nightly/dashboard",
    tag: "latest",
    seed: "aspire-dashboard",
    createdAgo: 23 * DAY,
    registry: true,
    steps: [
      base("# debian.sh --arch 'amd64' out/ 'bookworm' '@1764547200'", debianRoot("bookworm")),
      cfg("ENV APP_UID=1654 ASPNETCORE_HTTP_PORTS=8080 DOTNET_RUNNING_IN_CONTAINER=true"),
      base("RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates libc6 libgcc-s1 libicu72 libssl3 libstdc++6 tzdata zlib1g && rm -rf /var/lib/apt/lists/* # buildkit", [x("/usr/lib/x86_64-linux-gnu/libicudata.so.72.1", 31_235_200), x("/usr/lib/x86_64-linux-gnu/libicuuc.so.72.1", 2_092_160), x("/usr/lib/x86_64-linux-gnu/libicui18n.so.72.1", 3_412_400), x("/usr/lib/x86_64-linux-gnu/libssl.so.3", 693_040), x("/usr/lib/x86_64-linux-gnu/libcrypto.so.3", 4_708_832), f("/var/lib/dpkg/status", 81_204)]),
      base("RUN groupadd --gid=$APP_UID app && useradd -l --uid=$APP_UID --gid=$APP_UID --create-home app # buildkit", [f("/etc/passwd", 970), f("/etc/group", 458), d("/home/app", { uid: 1654, gid: 1654 })]),
      cfg("ENV DOTNET_VERSION=9.0.10"),
      base("COPY /dotnet /usr/share/dotnet # buildkit", [
        x("/usr/share/dotnet/dotnet", 70_536),
        ...spread("netcore", DOTNET_LIBS.map((m) => `/usr/share/dotnet/shared/Microsoft.NETCore.App/9.0.10/${m}.dll`), 40_000, 14_000_000),
        x("/usr/share/dotnet/shared/Microsoft.NETCore.App/9.0.10/libcoreclr.so", 7_612_880),
        x("/usr/share/dotnet/shared/Microsoft.NETCore.App/9.0.10/libclrjit.so", 3_391_544),
        x("/usr/share/dotnet/shared/Microsoft.NETCore.App/9.0.10/libSystem.Native.so", 103_488),
        f("/usr/share/dotnet/LICENSE.txt", 1_116),
        f("/usr/share/dotnet/ThirdPartyNotices.txt", 45_133),
      ]),
      base("RUN ln -s /usr/share/dotnet/dotnet /usr/bin/dotnet # buildkit", [l("/usr/bin/dotnet", "/usr/share/dotnet/dotnet")]),
      cfg("ENV ASPNET_VERSION=9.0.10"),
      base("COPY /shared/Microsoft.AspNetCore.App /usr/share/dotnet/shared/Microsoft.AspNetCore.App # buildkit", spread("aspnet", ASPNET_LIBS.map((m) => `/usr/share/dotnet/shared/Microsoft.AspNetCore.App/9.0.10/${m}.dll`), 60_000, 3_800_000)),
      base("WORKDIR /app", [d("/app")]),
      base("COPY /app . # buildkit", [
        ...spread("dash", DASHBOARD_LIBS.map((m) => `/app/${m}.dll`), 80_000, 12_000_000),
        f("/app/Aspire.Dashboard.deps.json", 41_225),
        f("/app/Aspire.Dashboard.runtimeconfig.json", 552),
        f("/app/appsettings.json", 1_204),
        ...spread("dash-www", ["css/app.css", "js/app.js", "js/app-theme.js", "js/app-metrics.js", "img/aspire.svg", "framework/blazor.web.js"].map((m) => `/app/wwwroot/${m}`), 2_000, 160_000),
      ]),
      cfg("USER $APP_UID"),
      cfg("EXPOSE map[18888/tcp:{} 18889/tcp:{} 18890/tcp:{}]"),
      cfg('ENTRYPOINT ["dotnet" "/app/Aspire.Dashboard.dll"]'),
    ],
    config: {
      env: ["PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin", "APP_UID=1654", "ASPNETCORE_HTTP_PORTS=8080", "DOTNET_RUNNING_IN_CONTAINER=true", "DOTNET_VERSION=9.0.10", "ASPNET_VERSION=9.0.10", "ASPNETCORE_URLS=http://+:18888", "DOTNET_DASHBOARD_OTLP_ENDPOINT_URL=http://+:18889"],
      cmd: null,
      entrypoint: ["dotnet", "/app/Aspire.Dashboard.dll"],
      workdir: "/app",
      user: "1654",
      exposed: ["18888/tcp", "18889/tcp", "18890/tcp"],
      volumes: [],
      labels: {
        "org.opencontainers.image.title": "Aspire Dashboard",
        "org.opencontainers.image.description": "A browser-based dashboard for viewing OpenTelemetry logs, traces and metrics.",
        "org.opencontainers.image.version": "9.5.2",
        "org.opencontainers.image.source": "https://github.com/dotnet/aspire",
        "org.opencontainers.image.vendor": "Microsoft",
        "org.opencontainers.image.licenses": "MIT",
      },
    },
  },
  {
    repository: "ubuntu",
    tag: "24.04",
    seed: "ubuntu",
    createdAgo: 34 * DAY,
    registry: true,
    steps: [
      cfg("ARG RELEASE"),
      cfg("ARG LAUNCHPAD_BUILD_ARCH"),
      cfg("LABEL org.opencontainers.image.ref.name=ubuntu"),
      cfg("LABEL org.opencontainers.image.version=24.04"),
      base("ADD file:6df775300d76441aa33f31b22c1afce8dfe35c8ffbc14ef27c27009235b12a95 in / ", debianRoot("noble")),
      cfg('CMD ["/bin/bash"]'),
    ],
    config: {
      env: ["PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"],
      cmd: ["/bin/bash"],
      entrypoint: null,
      workdir: "/",
      user: "",
      exposed: [],
      volumes: [],
      labels: { "org.opencontainers.image.ref.name": "ubuntu", "org.opencontainers.image.version": "24.04" },
    },
  },
];

// The previous build of shop-api, left dangling when `latest` moved on. It didn't clean npm's cache yet.
const NPM_CACHE: FileDef[] = spread("npm-cache", Array.from({ length: 24 }, (_, i) => `/root/.npm/_cacache/content-v2/sha512/${hex(`npm-cache-${i}`, 2)}/${hex(`npm-cache-blob-${i}`, 40)}`), 40_000, 2_400_000);
IMAGES.push({
  ...IMAGES[0],
  repository: null,
  tag: null,
  seed: "shop-api-prev",
  createdAgo: 2 * DAY + 5 * HOUR,
  steps: IMAGES[0].steps.map((s) => (s.instruction.includes("npm cache clean") ? { instruction: s.instruction.replace(" && npm cache clean --force", ""), files: [...(s.files ?? []), ...NPM_CACHE] } : s)),
});

// ?scenario=long (see world.ts): an image whose registry path, name and tag are all unusually long.
if (scenario === "long") {
  const ubuntu = IMAGES.find((i) => i.seed === "ubuntu")!;
  IMAGES.push({
    ...ubuntu,
    repository: "registry.internal.contoso-enterprise-platform.example.com/finance/customer-orders-reconciliation-service",
    tag: "2026.12.24-rc.3-linux-amd64",
    seed: "long-reconciliation",
    createdAgo: 2 * DAY,
    registry: true,
  });
}

// ?scenario=w1-image-updates-trust… (features/w1-image-updates-trust.ts): a Chainguard image, signed
// keyless by its release workflow, so the Trust panel has a verified signature to show.
if (scenario.startsWith("w1-image-updates-trust")) {
  const nginx = IMAGES.find((i) => i.seed === "nginx")!;
  IMAGES.push({ ...nginx, repository: "cgr.dev/chainguard/nginx", tag: "latest", seed: "chainguard-nginx", createdAgo: 8 * DAY, registry: true });
  // A private image whose registry wants a sign-in before it says anything.
  if (scenario === "w1-image-updates-trust-problems") IMAGES.push({ ...IMAGES[0], repository: "ghcr.io/contoso/billing", tag: "1.4", seed: "contoso-billing", createdAgo: 20 * DAY, registry: true });
}

// ───────────── Derived views ─────────────

export interface BuiltImage {
  def: ImageDef;
  id: string;
  reference: string | null;
  layers: { step: number; diffId: string; files: FileDef[]; size: number }[];
  size: number;
  created: number;
}

const built: BuiltImage[] = IMAGES.map((def) => {
  const layers: BuiltImage["layers"] = [];
  def.steps.forEach((s, i) => {
    if (!s.files) return;
    // Layer identity follows its content, so shared base layers have the same diff_id across images.
    const diffId = sha(`layer:${s.instruction}:${s.files.length}:${def.seed === "shop-api-prev" && i > 10 ? "prev" : ""}`);
    layers.push({ step: i, diffId, files: s.files, size: s.files.reduce((n, f) => n + (f.size ?? 0), 0) + 512 });
  });
  const size = layers.reduce((n, l) => n + l.size, 0);
  return { def, id: sha(`image:${def.seed}`), reference: def.repository && def.tag ? `${def.repository}:${def.tag}` : null, layers, size, created: ago(def.createdAgo) };
});

export const images: BuiltImage[] = built;

export function findImage(ref: string | null | undefined): BuiltImage | undefined {
  if (!ref) return undefined;
  const bare = ref.replace(/^docker\.io\/(library\/)?/, "");
  return built.find((i) => i.reference === bare || i.id === ref || i.id.replace("sha256:", "").startsWith(ref.replace("sha256:", "")) || (i.reference && `${i.reference}`.startsWith(`${bare}:`)));
}

/** In-use counts, filled in once containers exist. */
export const imageUse = new Map<string, number>();

/** Pinned repositories, as `pins.rs` keeps them. Quayside pins the Aspire dashboard itself. */
const APP_PINS = ["mcr.microsoft.com/aspire/nightly/dashboard"];
const pins = new Map<string, PinOwner>(APP_PINS.map((r) => [r, "app"]));

/** Images a feature adds while the demo runs, such as the version an update replaced and keeps. */
export const extraImages: Image[] = [];

/** Takes an image out of the world, as `rmi` does with its last tag. */
export function removeImage(id: string): boolean {
  const at = built.findIndex((i) => i.id === id);
  if (at >= 0) built.splice(at, 1);
  const extra = extraImages.findIndex((i) => i.id === id);
  if (extra >= 0) extraImages.splice(extra, 1);
  return at >= 0 || extra >= 0;
}

export function setPin(reference: string, pinned: boolean) {
  // Unpinning a held image by its ID ends the hold, as pins.rs does.
  const held = extraImages.find((i) => i.id === reference && i.held);
  if (held && !pinned) {
    delete held.held;
    delete held.pin;
    return;
  }
  const repository = reference.replace(/@.*$/, "").replace(/:[^/]*$/, "");
  if (pinned) pins.set(repository, APP_PINS.includes(repository) ? "app" : "user");
  else pins.delete(repository);
}

export function imageList(): Image[] {
  return [
    ...built.map((i) => ({
      id: i.id,
      repository: i.def.repository,
      tag: i.def.tag,
      sizeBytes: i.size,
      createdAt: i.created,
      containers: imageUse.get(i.id) ?? 0,
      pin: (i.def.repository && pins.get(i.def.repository)) || undefined,
    })),
    ...extraImages.map((i) => ({ ...i })),
  ];
}

export function imageDigest(i: BuiltImage) {
  return i.def.registry ? sha(`digest:${i.def.seed}`) : null;
}

export function imageInspect(i: BuiltImage) {
  const c = i.def.config;
  return {
    Id: i.id,
    RepoTags: i.reference ? [i.reference] : [],
    RepoDigests: imageDigest(i) && i.def.repository ? [`${i.def.repository}@${imageDigest(i)}`] : [],
    Parent: "",
    Comment: "buildkit.dockerfile.v0",
    Created: isoAgo(i.def.createdAgo),
    DockerVersion: "",
    Author: "",
    Config: {
      Hostname: "",
      Domainname: "",
      User: c.user,
      AttachStdin: false,
      AttachStdout: false,
      AttachStderr: false,
      ExposedPorts: Object.fromEntries(c.exposed.map((p) => [p, {}])),
      Tty: false,
      OpenStdin: false,
      StdinOnce: false,
      Env: c.env,
      Cmd: c.cmd,
      Healthcheck: c.healthcheck ? { Test: c.healthcheck, Interval: 10_000_000_000, Timeout: 3_000_000_000, StartPeriod: 5_000_000_000, Retries: 3 } : undefined,
      Image: "",
      Volumes: c.volumes.length ? Object.fromEntries(c.volumes.map((v) => [v, {}])) : null,
      WorkingDir: c.workdir,
      Entrypoint: c.entrypoint,
      OnBuild: null,
      Labels: Object.keys(c.labels).length ? c.labels : null,
      StopSignal: i.def.seed === "nginx" ? "SIGQUIT" : i.def.seed === "postgres" ? "SIGINT" : undefined,
    },
    Architecture: "amd64",
    Os: "linux",
    Size: i.size,
    GraphDriver: { Name: "overlayfs", Data: null },
    RootFS: { Type: "layers", Layers: i.layers.map((l) => l.diffId) },
    Metadata: { LastTagTime: isoAgo(i.def.createdAgo - 30) },
  };
}

export function imageHistory(i: BuiltImage): HistoryEntry[] {
  return i.def.steps
    .map((s) => {
      const layer = s.files ? i.layers.find((l) => l.files === s.files) : undefined;
      return { createdBy: s.instruction, sizeBytes: layer?.size ?? 0, createdAt: isoAgo(i.def.createdAgo), comment: s.instruction.includes("buildkit") ? "buildkit.dockerfile.v0" : "" };
    })
    .reverse();
}

export function imageLayers(i: BuiltImage): ImageLayers {
  return {
    reference: i.reference ?? i.id,
    digest: imageDigest(i),
    platform: "linux/amd64",
    platforms: [],
    layers: i.layers.map((l) => ({ diffId: l.diffId, size: l.size, blob: null, mediaType: null, ready: true })),
    steps: i.def.steps.map((s) => ({ instruction: s.instruction, created: isoAgo(i.def.createdAgo), layer: s.files ? i.layers.findIndex((l) => l.files === s.files) : null })),
    remote: false,
  };
}

/** A registry's view of an image: compressed blob sizes, and several platforms to pick from. */
export function remoteLayers(reference: string, platform: string | null): ImageLayers {
  const i = findImage(reference) ?? built.find((b) => b.def.seed === "nginx")!;
  return {
    reference,
    digest: sha(`digest:${reference}`),
    platform: platform ?? "linux/amd64",
    platforms: ["linux/amd64", "linux/arm64", "linux/arm/v7", "linux/ppc64le", "linux/s390x"],
    layers: i.layers.map((l) => ({ diffId: l.diffId, size: Math.round(l.size * 0.38), blob: sha(`blob:${l.diffId}`), mediaType: "application/vnd.oci.image.layer.v1.tar+gzip", ready: true })),
    steps: imageLayers(i).steps,
    remote: true,
  };
}

// ───────────── Trees ─────────────

interface Entry {
  kind: number;
  size: number;
  mode: number;
  uid: number;
  gid: number;
  link: string;
  layer: number;
  mtime: number;
}

const KIND = { file: 0, dir: 1, symlink: 2 } as const;

function entryOf(file: FileDef, layer: number, mtime: number): Entry {
  return {
    kind: file.kind === "dir" ? KIND.dir : file.kind === "symlink" ? KIND.symlink : KIND.file,
    size: file.kind === "dir" ? 0 : (file.size ?? 0),
    mode: file.mode ?? (file.kind === "dir" ? 0o755 : 0o644),
    uid: file.uid ?? 0,
    gid: file.gid ?? file.uid ?? 0,
    link: file.link ?? "",
    layer,
    mtime,
  };
}

function parents(path: string) {
  const parts = path.split("/").filter(Boolean);
  return parts.slice(0, -1).map((_, i) => `/${parts.slice(0, i + 1).join("/")}`);
}

/** The filesystem after `upTo` layers, by path. */
export function mergedFs(image: BuiltImage, upTo = image.layers.length - 1): Map<string, Entry> {
  const fs = new Map<string, Entry>();
  image.layers.slice(0, upTo + 1).forEach((layer, index) => {
    const mtime = image.created - (image.layers.length - index) * 40;
    for (const file of layer.files) {
      if (file.removed) {
        for (const key of [...fs.keys()]) if (key === file.path || key.startsWith(`${file.path}/`)) fs.delete(key);
        continue;
      }
      for (const p of parents(file.path)) if (!fs.has(p)) fs.set(p, entryOf({ path: p, kind: "dir" }, index, mtime));
      fs.set(file.path, entryOf(file, index, mtime));
    }
  });
  return fs;
}

const treeCache = new Map<string, LayerTree>();

export function layerTree(chain: string[], layer: number, merged: boolean): LayerTree {
  const key = `${chain.join(",")}|${layer}|${merged}`;
  const cached = treeCache.get(key);
  if (cached) return cached;
  const image = built.find((i) => i.layers.length >= chain.length && chain.every((d, n) => i.layers[n].diffId === d)) ?? built[0];
  const below = layer > 0 ? mergedFs(image, layer - 1) : new Map<string, Entry>();
  const current = image.layers[layer];
  const mtime = image.created - (image.layers.length - layer) * 40;
  const changes = new Map<string, number>();
  const totals = { added: 0, modified: 0, removed: 0, addedBytes: 0, modifiedBytes: 0, removedBytes: 0, files: 0, bytes: 0 };
  for (const file of current?.files ?? []) {
    const existed = below.has(file.path);
    if (file.removed) {
      changes.set(file.path, 3);
      totals.removed++;
      totals.removedBytes += [...below.entries()].filter(([p]) => p === file.path || p.startsWith(`${file.path}/`)).reduce((n, [, e]) => n + e.size, 0);
    } else if (file.kind !== "dir" || !existed) {
      const change = existed ? 2 : 1;
      changes.set(file.path, change);
      if (file.kind !== "dir") {
        if (change === 1) (totals.added++, (totals.addedBytes += file.size ?? 0));
        else (totals.modified++, (totals.modifiedBytes += file.size ?? 0));
      }
    }
  }

  let entries: Map<string, Entry>;
  if (merged) {
    entries = mergedFs(image, layer);
    // Removed paths still show, marked, so you can see what this layer took away.
    for (const file of current?.files ?? []) if (file.removed) entries.set(file.path, entryOf({ ...file, kind: file.kind ?? "file" }, layer, mtime));
  } else {
    entries = new Map();
    for (const file of current?.files ?? []) {
      for (const p of parents(file.path)) if (!entries.has(p)) entries.set(p, below.get(p) ?? entryOf({ path: p, kind: "dir" }, layer, mtime));
      entries.set(file.path, entryOf(file, layer, mtime));
    }
  }

  // Parents before children, as the tree builder expects.
  const paths = [...entries.keys()].sort((a, b) => (a < b ? -1 : 1));
  const index = new Map<string, number>();
  const nodes: LayerNode[] = [];
  for (const path of paths) {
    const e = entries.get(path)!;
    const slash = path.lastIndexOf("/");
    const parent = slash <= 0 ? -1 : (index.get(path.slice(0, slash)) ?? -1);
    let change = changes.get(path) ?? 0;
    if (change === 0 && e.kind === KIND.dir && !below.has(path) && current?.files.some((f) => f.path.startsWith(`${path}/`))) change = 1;
    index.set(path, nodes.length);
    nodes.push([path.slice(slash + 1), parent, e.kind, change, e.size, e.mode, e.uid, e.gid, e.mtime, e.link, e.layer]);
    if (e.kind !== KIND.dir && change !== 3) {
      totals.files++;
      totals.bytes += e.size;
    }
  }
  const tree: LayerTree = { nodes, baseline: true, totals };
  treeCache.set(key, tree);
  return tree;
}

export function layerFile(diffId: string, path: string): FileDef | undefined {
  for (const i of built) for (const l of i.layers) if (l.diffId === diffId) return l.files.find((f) => f.path === path);
  return undefined;
}

// ───────────── Efficiency ─────────────

const CACHE_ROOTS: [string, string, string][] = [
  ["apk", "apk package cache left in the image", "/var/cache/apk/"],
  ["apt", "apt package lists left in the image", "/var/lib/apt/lists/"],
  ["npm", "npm cache left in the image", "/root/.npm/"],
  ["pip", "pip cache left in the image", "/root/.cache/pip/"],
];
const CACHE_FIX: Record<string, string> = {
  apk: "Install with `apk add --no-cache`.",
  apt: "End the RUN that runs `apt-get update` and `apt-get install` with `&& rm -rf /var/lib/apt/lists/*`.",
  npm: "Run `npm cache clean --force` in the same RUN as `npm ci`, or use a cache mount: `RUN --mount=type=cache,target=/root/.npm npm ci`.",
  pip: "Install with `pip install --no-cache-dir`.",
};

/** The same analysis as layers/efficiency.rs, over the fixture's layers: Dive's score, then where the space goes. */
export function layerEfficiency(chain: string[], instructions: string[]): ImageEfficiency {
  const image = built.find((i) => i.layers.length === chain.length && chain.every((d, n) => i.layers[n].diffId === d)) ?? built[0];
  const seen = new Map<string, { total: number; smallest: number; sightings: EfficiencySighting[] }>();
  const record = (path: string, sighting: EfficiencySighting) => {
    const s = seen.get(path) ?? { total: 0, smallest: Infinity, sightings: [] };
    s.total += sighting.size;
    s.smallest = Math.min(s.smallest, sighting.size);
    s.sightings.push(sighting);
    seen.set(path, s);
  };
  const stacked = new Map<string, { dir: boolean; size: number }>();
  const inside = <T,>(map: Map<string, T>, dir: string) => [...map.keys()].filter((k) => k.startsWith(`${dir}/`));
  const hidden: ImageEfficiency["hidden"] = [];
  image.layers.forEach((layer, n) => {
    const folders = new Set(layer.files.flatMap((f) => parents(f.path)));
    for (const f of layer.files) {
      if (f.removed) {
        const below = stacked.get(f.path);
        record(f.path, { layer: n, size: below?.dir ? inside(stacked, f.path).reduce((sum, k) => sum + stacked.get(k)!.size, 0) : 0, removed: true });
      } else if (!folders.has(f.path)) {
        record(f.path, { layer: n, size: f.kind === "dir" ? 0 : (f.size ?? 0), removed: false });
      }
    }
    const before = n > 0 ? mergedFs(image, n - 1) : new Map<string, Entry>();
    for (const f of layer.files.filter((x) => x.removed && (seen.get(x.path)?.sightings.length ?? 0) < 2)) {
      const files = inside(before, f.path).map((k) => before.get(k)!).filter((e) => e.kind !== KIND.dir);
      if (files.length) hidden.push({ path: f.path, bytes: files.reduce((s, e) => s + e.size, 0), files: files.length, layers: [...new Set(files.map((e) => e.layer))].sort((a, b) => a - b), removedIn: n, opaque: false });
      for (const k of [f.path, ...inside(stacked, f.path)]) stacked.delete(k);
    }
    for (const p of folders) stacked.set(p, { dir: false, size: 0 });
    for (const f of layer.files) if (!f.removed) stacked.set(f.path, { dir: f.kind === "dir", size: f.kind === "dir" ? 0 : (f.size ?? 0) });
  });

  let smallest = 0;
  let total = 0;
  for (const s of seen.values()) (smallest += s.smallest), (total += s.total);
  const layers = image.layers.map((l, n) => ({ layer: n, bytes: l.files.reduce((s, f) => s + (f.kind === "dir" || f.removed ? 0 : (f.size ?? 0)), 0), files: l.files.filter((f) => f.kind !== "dir" && !f.removed).length, wasted: 0, instruction: instructions[n] ?? "" }));
  const wasted = [...seen.entries()].filter(([, s]) => s.sightings.length > 1);
  for (const [, s] of wasted) for (const x of s.sightings) layers[x.layer].wasted += x.size;
  const finalFs = [...mergedFs(image).entries()].filter(([, e]) => e.kind !== KIND.dir);
  const folders = new Map<string, { size: number; files: number }>();
  for (const [path, e] of finalFs) {
    for (const p of parents(path)) {
      const f = folders.get(p) ?? { size: 0, files: 0 };
      f.size += e.size;
      f.files++;
      folders.set(p, f);
    }
  }
  const suggestions: EfficiencySuggestion[] = CACHE_ROOTS.flatMap(([id, title, root]) => {
    const files = finalFs.filter(([p, e]) => p.startsWith(root) && e.size > 0).map(([path, e]) => ({ path, size: e.size, layer: e.layer, removedIn: null, folder: false }));
    const bytes = files.reduce((s, f) => s + f.size, 0);
    return bytes >= 64 << 10 ? [{ kind: "cache" as const, id, title, detail: CACHE_FIX[id], bytes, files: files.sort((a, b) => b.size - a.size), more: 0, ignore: [] }] : [];
  });
  const meaningful = wasted.filter(([, s]) => s.total > 0).sort((a, b) => b[1].total - a[1].total);
  return {
    score: total === 0 ? 1 : smallest / total,
    wastedBytes: wasted.reduce((sum, [, s]) => sum + s.total, 0),
    totalBytes: layers.reduce((s, l) => s + l.bytes, 0),
    userBytes: layers.slice(1).reduce((s, l) => s + l.bytes, 0),
    wastedFiles: meaningful.length,
    wasted: meaningful.slice(0, 200).map(([path, s]) => ({ path, bytes: s.total, sightings: s.sightings })),
    hiddenBytes: hidden.reduce((s, h) => s + h.bytes, 0),
    hidden: hidden.sort((a, b) => b.bytes - a.bytes),
    files: finalFs.length,
    bytes: finalFs.reduce((s, [, e]) => s + e.size, 0),
    largestFiles: finalFs
      .map(([path, e]) => ({ path, size: e.size, layer: e.layer }))
      .sort((a, b) => b.size - a.size)
      .slice(0, 100),
    largestFolders: [...folders.entries()]
      .map(([path, f]) => ({ path, ...f }))
      .sort((a, b) => b.size - a.size)
      .slice(0, 50),
    layers,
    suggestions,
  };
}

// ───────────── Comparing ─────────────

const byChain = (chain: string[]) => built.find((i) => i.layers.length === chain.length && chain.every((d, n) => i.layers[n].diffId === d)) ?? built[0];

function osOf(fs: Map<string, Entry>): CompareOs | null {
  if (fs.has("/etc/alpine-release")) return { id: "alpine", name: "Alpine Linux", version: "3.22.2", pretty: "Alpine Linux v3.22" };
  const release = fs.get("/usr/lib/os-release");
  if (!release) return null;
  return release.size === 386
    ? { id: "ubuntu", name: "Ubuntu", version: "24.04", pretty: "Ubuntu 24.04.3 LTS" }
    : { id: "debian", name: "Debian GNU/Linux", version: "12", pretty: "Debian GNU/Linux 12 (bookworm)" };
}

function pairsOf(a: Record<string, string>, b: Record<string, string>): ComparePair[] {
  return [...new Set([...Object.keys(a), ...Object.keys(b)])].sort().map((key) => ({ key, a: a[key] ?? null, b: b[key] ?? null }));
}

const envMap = (env: string[]) => Object.fromEntries(env.map((line) => [line.split("=")[0], line.slice(line.indexOf("=") + 1)]));
const setMap = (items: string[]) => Object.fromEntries(items.map((i) => [i, ""]));
const argv = (items: string[] | null) => (items?.length ? JSON.stringify(items) : null);

/** The same comparison as layers/compare.rs, over the fixture's images: what they are, their layers, then their files. */
export function compareImages(chainA: string[], chainB: string[]): CompareEvent[] {
  const [a, b] = [byChain(chainA), byChain(chainB)];
  const [fa, fb] = [mergedFs(a), mergedFs(b)];
  const [ca, cb] = [a.def.config, b.def.config];
  const instruction = (image: BuiltImage, i: number) => image.def.steps[image.layers[i].step].instruction.replace(/ # buildkit$/, "");
  const settings = (
    [
      ["entrypoint", argv(ca.entrypoint), argv(cb.entrypoint)],
      ["cmd", argv(ca.cmd), argv(cb.cmd)],
      ["user", ca.user || null, cb.user || null],
      ["workdir", ca.workdir || null, cb.workdir || null],
      ["healthcheck", argv(ca.healthcheck ?? null), argv(cb.healthcheck ?? null)],
    ] as [string, string | null, string | null][]
  )
    .filter(([, x, y]) => x != null || y != null)
    .map(([key, x, y]) => ({ key, a: x, b: y }));
  const semantic: CompareSemantic = {
    os: [osOf(fa), osOf(fb)],
    platform: ["linux/amd64", "linux/amd64"],
    bytes: [a.size, b.size],
    layers: [a.layers.length, b.layers.length],
    config: [true, true],
    settings,
    env: pairsOf(envMap(ca.env), envMap(cb.env)),
    labels: pairsOf(ca.labels, cb.labels),
    ports: pairsOf(setMap(ca.exposed), setMap(cb.exposed)),
    volumes: pairsOf(setMap(ca.volumes), setMap(cb.volumes)),
  };

  // Shared layers line up by diff_id in order; between them, layers pair up as changed.
  const ref = (image: BuiltImage, i: number) => ({ index: i, diffId: image.layers[i].diffId, size: image.layers[i].size, files: image.layers[i].files.filter((f) => f.kind !== "dir" && !f.removed).length, instruction: instruction(image, i) });
  const pairs: CompareLayers["pairs"] = [];
  const totals: CompareLayers["totals"] = { shared: 0, sharedBytes: 0, changed: 0, added: 0, removed: 0, onlyBytes: [0, 0] };
  let [i, j] = [0, 0];
  while (i < a.layers.length || j < b.layers.length) {
    const x = i < a.layers.length ? ref(a, i) : null;
    const y = j < b.layers.length ? ref(b, j) : null;
    if (x && y && x.diffId === y.diffId) {
      pairs.push({ status: "shared", a: x, b: y });
      totals.shared++;
      totals.sharedBytes += x.size;
    } else {
      const status = x && y ? "changed" : x ? "removed" : "added";
      pairs.push({ status, a: x, b: y });
      totals[status]++;
      totals.onlyBytes[0] += x?.size ?? 0;
      totals.onlyBytes[1] += y?.size ?? 0;
    }
    i++;
    j++;
  }

  const rows: CompareRow[] = [];
  const files: CompareTotals = { added: 0, addedBytes: 0, removed: 0, removedBytes: 0, changed: 0, changedBytes: [0, 0], unchanged: 0, files: [0, 0], bytes: [0, 0] };
  const children = (fs: Map<string, Entry>, dir: string) => [...fs.keys()].some((p) => p.startsWith(`${dir}/`));
  for (const path of [...new Set([...fa.keys(), ...fb.keys()])].sort()) {
    const x = fa.get(path);
    const y = fb.get(path);
    if (x && x.kind !== KIND.dir) (files.files[0]++, (files.bytes[0] += x.size));
    if (y && y.kind !== KIND.dir) (files.files[1]++, (files.bytes[1] += y.size));
    if (x && !y) {
      if (x.kind === KIND.dir && children(fa, path)) continue;
      if (x.kind !== KIND.dir) (files.removed++, (files.removedBytes += x.size));
      rows.push([path, 3, x.kind, x.size, 0, x.mode, 0, x.layer, -1, 0, x.link, ""]);
    } else if (y && !x) {
      if (y.kind === KIND.dir && children(fb, path)) continue;
      if (y.kind !== KIND.dir) (files.added++, (files.addedBytes += y.size));
      rows.push([path, 1, y.kind, 0, y.size, 0, y.mode, -1, y.layer, 0, "", y.link]);
    } else if (x && y) {
      const sameLayer = a.layers[x.layer].diffId === b.layers[y.layer].diffId;
      let what = 0;
      if (x.kind !== y.kind) what |= 1;
      if (x.kind === KIND.file && y.kind === KIND.file && x.size !== y.size) what |= 2 | 4;
      else if (x.kind === KIND.file && !sameLayer) what |= 4;
      if (x.mode !== y.mode) what |= 8;
      if (x.uid !== y.uid || x.gid !== y.gid) what |= 16;
      if (x.link !== y.link) what |= 32;
      if (!what || (x.kind === KIND.dir && y.kind === KIND.dir && !(what & 24))) {
        if (y.kind !== KIND.dir) files.unchanged++;
        continue;
      }
      files.changed++;
      files.changedBytes[0] += x.size;
      files.changedBytes[1] += y.size;
      rows.push([path, 2, y.kind, x.size, y.size, x.mode, y.mode, x.layer, y.layer, what, x.link, y.link]);
    }
  }
  const folder = (p: string) => p.slice(0, p.lastIndexOf("/"));
  rows.sort((r, s) => (folder(r[0]) < folder(s[0]) ? -1 : folder(r[0]) > folder(s[0]) ? 1 : r[0] < s[0] ? -1 : 1));
  const chunks: CompareEvent[] = [];
  for (let k = 0; k < rows.length; k += 400) chunks.push({ kind: "files", rows: rows.slice(k, k + 400) });
  return [{ kind: "summary", semantic, layers: { pairs, totals } }, ...chunks, { kind: "done", totals: files }];
}

/** A line diff of a changed text file, made up from its name so every change reads plausibly. */
export function compareFile(path: string): TextDiff {
  const name = path.split("/").pop() ?? path;
  const lines: TextDiff["lines"] = [
    { kind: "context", old: 1, new: 1, text: `// ${name}` },
    { kind: "context", old: 2, new: 2, text: "'use strict';" },
    { kind: "remove", old: 3, new: null, text: "const timeout = 5000;" },
    { kind: "add", old: null, new: 3, text: "const timeout = Number(process.env.TIMEOUT ?? 5000);" },
    { kind: "context", old: 4, new: 4, text: "" },
    { kind: "gap", old: null, new: null, text: "" },
    { kind: "context", old: 40, new: 40, text: "module.exports = {" },
    { kind: "add", old: null, new: 41, text: "  timeout," },
    { kind: "context", old: 41, new: 42, text: "};" },
  ];
  return { binary: !/\.(m?js|ts|json|ya?ml|conf|txt|md|py|sh|cfg|ini|toml|html|css)$/.test(name), truncated: false, lines };
}

