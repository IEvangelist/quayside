/**
 * What completion offers that doesn't depend on the file: instructions' flags, `--mount` keys and
 * values, platforms, BuildKit's predefined ARGs and its check names, signals, shells and the users
 * common bases set up. Descriptions are read in the window's language each time.
 */
import { t } from "../i18n";

export interface Word {
  name: string;
  about: () => string;
}

const word = (name: string, about: () => string): Word => ({ name, about });

/** The instructions completion offers at the start of a line. MAINTAINER is left out: LABEL replaced it. */
export const KEYWORDS = ["FROM", "RUN", "COPY", "ADD", "WORKDIR", "ENV", "ARG", "EXPOSE", "USER", "CMD", "ENTRYPOINT", "LABEL", "VOLUME", "HEALTHCHECK", "SHELL", "STOPSIGNAL", "ONBUILD"];

/** Instructions whose arguments completion knows, so accepting one opens the list again. */
export const OPENS_AGAIN = new Set(["FROM", "COPY", "ADD", "USER", "SHELL", "STOPSIGNAL", "HEALTHCHECK", "ONBUILD", "ARG"]);

export interface Flag extends Word {
  /** Takes `=value`. */
  value: boolean;
  /** May be given more than once. */
  repeats?: boolean;
}

const flag = (name: string, about: () => string, value = true, repeats = false): Flag => ({ name, about, value, repeats });

const COPY_FLAGS = [
  flag("chown", () => t("dockerfileCompletion.flag.chown", "The user and group that own the copied files, such as node:node")),
  flag("chmod", () => t("dockerfileCompletion.flag.chmod", "The permissions of the copied files, such as 755")),
  flag("link", () => t("dockerfileCompletion.flag.link", "Copies into a layer of its own, so a change to an earlier layer doesn't rebuild it"), false),
  flag("exclude", () => t("dockerfileCompletion.flag.exclude", "Leaves out files that match a pattern"), true, true),
];

export const FLAGS: Record<string, Flag[]> = {
  FROM: [flag("platform", () => t("dockerfileCompletion.flag.fromPlatform", "The platform of the image to start from, such as linux/arm64"))],
  RUN: [
    flag("mount", () => t("dockerfileCompletion.flag.mount", "Mounts a cache, a secret, an SSH agent, files from the build context or another stage, or a tmpfs while the command runs"), true, true),
    flag("network", () => t("dockerfileCompletion.flag.network", "The network the command gets: default, none or host")),
    flag("security", () => t("dockerfileCompletion.flag.security", "insecure runs the command with elevated privileges, when the builder allows it")),
  ],
  COPY: [
    flag("from", () => t("dockerfileCompletion.flag.from", "Copies from an earlier stage or an image instead of the build context")),
    ...COPY_FLAGS,
    flag("parents", () => t("dockerfileCompletion.flag.parents", "Keeps the sources' parent folders under the destination"), false),
  ],
  ADD: [
    flag("checksum", () => t("dockerfileCompletion.flag.checksum", "The checksum a downloaded file must match, such as sha256:…")),
    flag("keep-git-dir", () => t("dockerfileCompletion.flag.keepGitDir", "Keeps the .git folder when adding a Git repository"), false),
    ...COPY_FLAGS,
  ],
  HEALTHCHECK: [
    flag("interval", () => t("dockerfileCompletion.flag.interval", "How long between checks. 30s unless you say")),
    flag("timeout", () => t("dockerfileCompletion.flag.timeout", "How long a check may take before it counts as failed. 30s unless you say")),
    flag("start-period", () => t("dockerfileCompletion.flag.startPeriod", "How long a starting container has before failures count. 0s unless you say")),
    flag("start-interval", () => t("dockerfileCompletion.flag.startInterval", "How long between checks during the start period. 5s unless you say")),
    flag("retries", () => t("dockerfileCompletion.flag.retries", "How many failures in a row make the container unhealthy. 3 unless you say")),
  ],
};

/** Values for flags other than `--mount` and `--from`, which have their own. */
export function flagValues(flag: string): Word[] {
  switch (flag) {
    case "platform":
      return PLATFORMS;
    case "network":
      return [
        word("default", () => t("dockerfileCompletion.network.default", "The build's usual network")),
        word("none", () => t("dockerfileCompletion.network.none", "No network at all")),
        word("host", () => t("dockerfileCompletion.network.host", "The host's network, when the builder allows it")),
      ];
    case "security":
      return [
        word("sandbox", () => t("dockerfileCompletion.security.sandbox", "The usual sandbox")),
        word("insecure", () => t("dockerfileCompletion.security.insecure", "Elevated privileges, when the builder allows them")),
      ];
    case "chmod":
      return [
        word("755", () => t("dockerfileCompletion.chmod.everyoneRuns", "Everyone reads and runs, the owner writes")),
        word("644", () => t("dockerfileCompletion.chmod.everyoneReads", "Everyone reads, the owner writes")),
        word("600", () => t("dockerfileCompletion.chmod.ownerOnly", "Only the owner reads and writes")),
      ];
    case "link":
    case "keep-git-dir":
      return [word("true", () => ""), word("false", () => "")];
    case "checksum":
      return [word("sha256:", () => t("dockerfileCompletion.checksum.sha256", "A SHA-256 checksum, in hex"))];
    case "interval":
    case "timeout":
      return ["30s", "10s", "5s", "1m"].map((v) => word(v, () => ""));
    case "start-period":
      return ["10s", "30s", "1m"].map((v) => word(v, () => ""));
    case "start-interval":
      return ["5s", "2s"].map((v) => word(v, () => ""));
    case "retries":
      return ["3", "5"].map((v) => word(v, () => ""));
    default:
      return [];
  }
}

export const PLATFORMS: Word[] = [
  word("$BUILDPLATFORM", () => t("dockerfileCompletion.platform.build", "The platform of the computer that builds, so the stage runs natively")),
  word("$TARGETPLATFORM", () => t("dockerfileCompletion.platform.target", "The platform being built for")),
  ...["linux/amd64", "linux/arm64", "linux/arm/v7", "linux/arm/v6", "linux/386", "linux/ppc64le", "linux/s390x", "linux/riscv64", "windows/amd64"].map((p) => word(p, () => "")),
];

export interface MountKey extends Word {
  /** The mount types it applies to; all when absent. */
  types?: string[];
}

export const MOUNT_KEYS: MountKey[] = [
  { name: "type", about: () => t("dockerfileCompletion.mount.type", "bind, cache, tmpfs, secret or ssh. bind unless you say") },
  { name: "target", about: () => t("dockerfileCompletion.mount.target", "Where it's mounted while the command runs") },
  { name: "source", about: () => t("dockerfileCompletion.mount.source", "The path to mount from the build context, the stage or the image"), types: ["bind", "cache"] },
  { name: "from", about: () => t("dockerfileCompletion.mount.from", "The stage or image a bind or cache mount comes from"), types: ["bind", "cache"] },
  { name: "id", about: () => t("dockerfileCompletion.mount.id", "The cache's name, or the secret's or SSH agent's ID"), types: ["cache", "secret", "ssh"] },
  { name: "sharing", about: () => t("dockerfileCompletion.mount.sharing", "How builds share the cache: shared, private or locked"), types: ["cache"] },
  { name: "mode", about: () => t("dockerfileCompletion.mount.mode", "The permissions of the mount, such as 0755"), types: ["cache", "secret", "ssh"] },
  { name: "uid", about: () => t("dockerfileCompletion.mount.uid", "The user ID that owns the mount"), types: ["cache", "secret", "ssh"] },
  { name: "gid", about: () => t("dockerfileCompletion.mount.gid", "The group ID that owns the mount"), types: ["cache", "secret", "ssh"] },
  { name: "required", about: () => t("dockerfileCompletion.mount.required", "Fails the build when the secret or SSH agent isn't given"), types: ["secret", "ssh"] },
  { name: "env", about: () => t("dockerfileCompletion.mount.env", "Puts the secret in an environment variable instead of a file"), types: ["secret"] },
  { name: "rw", about: () => t("dockerfileCompletion.mount.rw", "Lets the command write to the mount; what it writes isn't kept"), types: ["bind"] },
  { name: "size", about: () => t("dockerfileCompletion.mount.size", "The most the tmpfs holds, in bytes"), types: ["tmpfs"] },
];

/** Where package managers keep their caches, for `--mount=type=cache,target=`. */
// i18n-ignore-start: package managers' own names
export const CACHE_TARGETS: { path: string; tool: string }[] = [
  { path: "/root/.npm", tool: "npm" },
  { path: "/usr/local/share/.cache/yarn", tool: "Yarn" },
  { path: "/root/.local/share/pnpm/store", tool: "pnpm" },
  { path: "/root/.cache/pip", tool: "pip" },
  { path: "/var/cache/apt", tool: "apt" },
  { path: "/var/lib/apt", tool: "apt" },
  { path: "/etc/apk/cache", tool: "apk" },
  { path: "/go/pkg/mod", tool: "Go" },
  { path: "/root/.cache/go-build", tool: "Go" },
  { path: "/root/.nuget/packages", tool: "NuGet" },
  { path: "/usr/local/cargo/registry", tool: "Cargo" },
  { path: "/root/.m2", tool: "Maven" },
  { path: "/root/.gradle", tool: "Gradle" },
  { path: "/root/.gem", tool: "RubyGems" },
  { path: "/tmp/cache", tool: "Composer" },
];
// i18n-ignore-end

export function mountValues(key: string): Word[] {
  switch (key) {
    case "type":
      return [
        word("cache", () => t("dockerfileCompletion.mountType.cache", "A cache kept between builds, for package managers")),
        word("bind", () => t("dockerfileCompletion.mountType.bind", "Files from the build context, a stage or an image, without copying them")),
        word("secret", () => t("dockerfileCompletion.mountType.secret", "A secret given to the build, such as a token, kept out of the image")),
        word("ssh", () => t("dockerfileCompletion.mountType.ssh", "The SSH agent, to clone private repositories")),
        word("tmpfs", () => t("dockerfileCompletion.mountType.tmpfs", "A folder in memory")),
      ];
    case "sharing":
      return [
        word("locked", () => t("dockerfileCompletion.sharing.locked", "Builds take turns with the cache")),
        word("shared", () => t("dockerfileCompletion.sharing.shared", "Builds use the cache at the same time. The usual choice")),
        word("private", () => t("dockerfileCompletion.sharing.private", "A build gets a cache of its own while another uses it")),
      ];
    case "required":
    case "rw":
      return [word("true", () => ""), word("false", () => "")];
    case "mode":
      return [word("0755", () => ""), word("0700", () => ""), word("0400", () => "")];
    case "uid":
    case "gid":
      return [word("0", () => ""), word("1000", () => ""), word("65532", () => "")];
    case "target":
    case "dst":
    case "destination":
      return CACHE_TARGETS.map((c) => word(c.path, () => t("dockerfileCompletion.cacheTarget", "{{tool}}'s cache", { tool: c.tool })));
    default:
      return [];
  }
}

export const PREDEFINED_ARGS: Word[] = [
  word("TARGETPLATFORM", () => t("dockerfileCompletion.arg.targetPlatform", "The platform being built for, such as linux/arm64")),
  word("TARGETOS", () => t("dockerfileCompletion.arg.targetOs", "The OS being built for, such as linux")),
  word("TARGETARCH", () => t("dockerfileCompletion.arg.targetArch", "The architecture being built for, such as arm64")),
  word("TARGETVARIANT", () => t("dockerfileCompletion.arg.targetVariant", "The architecture's variant being built for, such as v7")),
  word("BUILDPLATFORM", () => t("dockerfileCompletion.arg.buildPlatform", "The platform of the computer that builds, such as linux/amd64")),
  word("BUILDOS", () => t("dockerfileCompletion.arg.buildOs", "The OS of the computer that builds")),
  word("BUILDARCH", () => t("dockerfileCompletion.arg.buildArch", "The architecture of the computer that builds")),
  word("BUILDVARIANT", () => t("dockerfileCompletion.arg.buildVariant", "The architecture's variant of the computer that builds")),
  ...["HTTP_PROXY", "HTTPS_PROXY", "FTP_PROXY", "NO_PROXY", "ALL_PROXY", "http_proxy", "https_proxy", "ftp_proxy", "no_proxy", "all_proxy"].map((name) =>
    word(name, () => t("dockerfileCompletion.arg.proxy", "A proxy setting the build passes to RUN without an ARG")),
  ),
];

/** Predefined ARGs a stage has to declare with ARG before RUN and the rest can use them; FROM lines have them anyway. */
export const DECLARE_FIRST = new Set(["TARGETPLATFORM", "TARGETOS", "TARGETARCH", "TARGETVARIANT", "BUILDPLATFORM", "BUILDOS", "BUILDARCH", "BUILDVARIANT"]);

const usr = () => t("dockerfileCompletion.signal.usr", "Means what the program says it means");

export const SIGNALS: Word[] = [
  word("SIGTERM", () => t("dockerfileCompletion.signal.term", "Asks the process to stop. What docker stop sends unless you say")),
  word("SIGINT", () => t("dockerfileCompletion.signal.int", "What Ctrl+C sends")),
  word("SIGQUIT", () => t("dockerfileCompletion.signal.quit", "nginx finishes the requests it's serving before it stops")),
  word("SIGWINCH", () => t("dockerfileCompletion.signal.winch", "Apache httpd stops gracefully")),
  word("SIGHUP", () => t("dockerfileCompletion.signal.hup", "Many servers read their configuration again")),
  word("SIGUSR1", usr),
  word("SIGUSR2", usr),
  word("SIGKILL", () => t("dockerfileCompletion.signal.kill", "Stops the process at once, with no chance to clean up")),
];

/** BuildKit's build checks, for `# check=skip=`. */
export const CHECKS: Word[] = [
  word("ConsistentInstructionCasing", () => t("dockerfileCompletion.check.consistentInstructionCasing", "Instructions written in mixed case")),
  word("CopyIgnoredFile", () => t("dockerfileCompletion.check.copyIgnoredFile", "COPY or ADD of a file .dockerignore leaves out")),
  word("DuplicateStageName", () => t("dockerfileCompletion.check.duplicateStageName", "Two stages with the same name")),
  word("ExposeInvalidFormat", () => t("dockerfileCompletion.check.exposeInvalidFormat", "EXPOSE with an IP address or a host port")),
  word("ExposeProtoCasing", () => t("dockerfileCompletion.check.exposeProtoCasing", "EXPOSE with a protocol in upper case")),
  word("FromAsCasing", () => t("dockerfileCompletion.check.fromAsCasing", "FROM and AS in different cases")),
  word("FromPlatformFlagConstDisallowed", () => t("dockerfileCompletion.check.fromPlatformFlagConstDisallowed", "FROM --platform set to a fixed platform")),
  word("InvalidBaseImagePlatform", () => t("dockerfileCompletion.check.invalidBaseImagePlatform", "A base image without the platform being built")),
  word("InvalidDefaultArgInFrom", () => t("dockerfileCompletion.check.invalidDefaultArgInFrom", "An ARG default that leaves FROM without an image")),
  word("InvalidDefinitionDescription", () => t("dockerfileCompletion.check.invalidDefinitionDescription", "A comment above a stage or ARG that doesn't start with its name")),
  word("JSONArgsRecommended", () => t("dockerfileCompletion.check.jsonArgsRecommended", "CMD or ENTRYPOINT in shell form")),
  word("LegacyKeyValueFormat", () => t("dockerfileCompletion.check.legacyKeyValueFormat", "ENV or LABEL written as key value instead of key=value")),
  word("MaintainerDeprecated", () => t("dockerfileCompletion.check.maintainerDeprecated", "MAINTAINER, which LABEL replaced")),
  word("MultipleInstructionsDisallowed", () => t("dockerfileCompletion.check.multipleInstructionsDisallowed", "More than one CMD, ENTRYPOINT or HEALTHCHECK in a stage")),
  word("NoEmptyContinuation", () => t("dockerfileCompletion.check.noEmptyContinuation", "An empty line inside a continued instruction")),
  word("RedundantTargetPlatform", () => t("dockerfileCompletion.check.redundantTargetPlatform", "FROM --platform=$TARGETPLATFORM, which FROM does anyway")),
  word("ReservedStageName", () => t("dockerfileCompletion.check.reservedStageName", "A stage named scratch or context")),
  word("SecretsUsedInArgOrEnv", () => t("dockerfileCompletion.check.secretsUsedInArgOrEnv", "A secret in an ARG or ENV, where the image keeps it")),
  word("StageNameCasing", () => t("dockerfileCompletion.check.stageNameCasing", "A stage name with upper-case letters")),
  word("UndefinedArgInFrom", () => t("dockerfileCompletion.check.undefinedArgInFrom", "FROM using an ARG that isn't declared above it")),
  word("UndefinedVar", () => t("dockerfileCompletion.check.undefinedVar", "A variable that isn't declared")),
  word("WorkdirRelativePath", () => t("dockerfileCompletion.check.workdirRelativePath", "WORKDIR with a relative path and no WORKDIR before it")),
];

/** Whether a base image is a Windows one, whose shell is PowerShell or cmd. */
export const isWindowsBase = (base: string | null) => !!base && /windows|servercore|nanoserver|ltsc20\d\d/i.test(base);

export function shells(base: string | null): Word[] {
  const linux = [
    word('["/bin/sh", "-c"]', () => t("dockerfileCompletion.shell.sh", "The usual shell on Linux")),
    word('["/bin/bash", "-o", "pipefail", "-c"]', () => t("dockerfileCompletion.shell.bash", "Bash, failing a pipe when any command in it fails")),
  ];
  const windows = [
    word('["powershell", "-Command", "$ErrorActionPreference = \'Stop\'; $ProgressPreference = \'SilentlyContinue\';"]', () =>
      t("dockerfileCompletion.shell.powershell", "Windows PowerShell, stopping at the first error"),
    ),
    word('["pwsh", "-Command"]', () => t("dockerfileCompletion.shell.pwsh", "PowerShell 7")),
    word('["cmd", "/S", "/C"]', () => t("dockerfileCompletion.shell.cmd", "The usual shell on Windows")),
  ];
  return isWindowsBase(base) ? [...windows, ...linux] : [...linux, ...windows];
}

/** The non-root users a base image sets up, best first, then a numeric ID that works anywhere. */
export function usersFor(base: string | null): Word[] {
  const b = (base ?? "").toLowerCase();
  const out: Word[] = [];
  if (/(^|\/)node(:|$)/.test(b) || b.startsWith("node:")) out.push(word("node", () => t("dockerfileCompletion.user.node", "The user Node.js images include, ID 1000")));
  if (b.startsWith("gcr.io/distroless/") || b.startsWith("cgr.dev/chainguard/")) out.push(word("nonroot", () => t("dockerfileCompletion.user.nonroot", "The user this image runs as when you say so, ID 65532")));
  if (b.startsWith("mcr.microsoft.com/dotnet/")) {
    out.push(word("$APP_UID", () => t("dockerfileCompletion.user.appUid", "The ID of the app user .NET 8 and later images include")));
    out.push(word("app", () => t("dockerfileCompletion.user.app", "The user .NET 8 and later images include")));
  }
  out.push(word("65532", () => t("dockerfileCompletion.user.numeric", "A user ID that needs no entry in /etc/passwd, as distroless images use")));
  return out;
}

export const DIRECTIVES: Word[] = [
  word("syntax=", () => t("dockerfileCompletion.directive.syntax", "Which Dockerfile syntax the builder reads the file with")),
  word("escape=", () => t("dockerfileCompletion.directive.escape", "The escape character: a backtick suits Windows paths")),
  word("check=", () => t("dockerfileCompletion.directive.check", "Build checks to skip, and whether a warning fails the build")),
];

export const SYNTAXES: Word[] = [
  word("docker/dockerfile:1", () => t("dockerfileCompletion.syntax.stable", "The newest stable 1.x syntax")),
  word("docker/dockerfile:1-labs", () => t("dockerfileCompletion.syntax.labs", "The newest 1.x syntax with labs features")),
];

export const CHECK_OPTIONS: Word[] = [
  word("skip=", () => t("dockerfileCompletion.checkOption.skip", "Checks to skip, separated by commas, or all")),
  word("error=true", () => t("dockerfileCompletion.checkOption.error", "A check's warning fails the build")),
];
