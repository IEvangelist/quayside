/**
 * Debug shells (docs/specs/w1-debug-shell.md): what each way can do for a container, and a pretend
 * BusyBox shell for both ways, so the chooser, the DEBUG chip and the Tools popover work in the demo.
 * `rates-api`, a Go service on a distroless image with no shell, joins the world in these scenarios.
 */
import type { EngineErrorPayload, EngineKind, TerminalEvent } from "../../../src/lib/api";
import type { DebugOptions, DebugSession, DebugStrategy, DebugToolbox, DebugWay } from "../../../src/lib/debugShell";
import { containerFs, listDir } from "../fs";
import { job, sender, type Handler } from "../plumbing";
import { pace } from "../params";
import { terminals } from "../terminal";
import { containerId, containerList, defOf, scenario } from "../world";

export const scenarios = {
  "w1-debug-shell": "rates-api, a distroless container with no shell, on WSL Containers, where Copy In is the way in.",
  "w1-debug-shell-toolbox": "rates-api on Docker Engine, where a toolbox can join it.",
  "w1-debug-shell-readonly": "rates-api with a read-only root on Docker Engine: only the toolbox works.",
  "w1-debug-shell-offline": "rates-api on WSL Containers when BusyBox can't be downloaded.",
};

const is = (name: string) => scenario === `w1-debug-shell-${name}`;
const NAMES: Record<EngineKind, string> = { wslc: "WSL Containers", docker: "Docker Engine", podman: "Podman", apple: "Apple Containers", windows: "Windows Containers" };
const TOOLBOX_ENGINES: EngineKind[] = ["docker", "podman"];
const ALL: EngineKind[] = ["wslc", "docker", "podman", "apple"];
const NO_TOOLBOX: Partial<Record<EngineKind, string>> = {
  wslc: "WSL Containers can't start a container inside another one's processes (wslc run has no --pid), so use Copy In.",
  apple: "Each of Apple's containers runs in its own VM, so a toolbox can't see another one's processes.",
  windows: "The debug toolbox is a Linux image, so it can't join a Windows container's processes.",
};
const BUSYBOX_BYTES = 1_214_736;
const ESC = "\x1b[";

function options(engine: EngineKind, id: string): DebugOptions {
  const def = defOf(id);
  const name = def?.name ?? id;
  const running = containerList().find((c) => c.id === containerId(name))?.state === "running";
  const readOnly = is("readonly") && name === "rates-api";
  const available = (strategy: DebugStrategy, engines: EngineKind[]): DebugWay => ({ strategy, engines, support: "available" });
  const no = (strategy: DebugStrategy, engines: EngineKind[], reason: string): DebugWay => ({ strategy, engines, support: "unsupported", reason });
  const stopped = `${name} isn't running. Start it to open a debug shell.`;
  const toolbox = !TOOLBOX_ENGINES.includes(engine)
    ? no("toolbox", TOOLBOX_ENGINES, NO_TOOLBOX[engine] ?? "")
    : running
      ? available("toolbox", TOOLBOX_ENGINES)
      : no("toolbox", TOOLBOX_ENGINES, stopped);
  const copy = engine === "windows"
    ? no("copy", ALL, "Copy In adds BusyBox, a Linux program, which can't run in a Windows container. Windows images have cmd or PowerShell already.")
    : !running
      ? no("copy", ALL, stopped)
      : readOnly
        ? no("copy", ALL, `${name}'s root folder is read-only, and ${NAMES[engine]}'s copy can't write into it. Use Toolbox, which leaves the container untouched.`)
        : available("copy", ALL);
  const recommended = [toolbox, copy].find((w) => w.support === "available")?.strategy ?? null;
  return { running, platform: "linux/amd64", ways: [toolbox, copy], recommended, copyBytes: BUSYBOX_BYTES, copyDir: readOnly ? null : "/.quayside-debug" };
}

/** What `ls` lists at a path in the container: a distroless root for rates-api, the demo's files for the rest. */
function entries(id: string, path: string): { name: string; dir: boolean; exec: boolean; size: number }[] | null {
  const def = defOf(id);
  if (def?.name === "rates-api") {
    const tree: Record<string, { name: string; dir: boolean; exec: boolean; size: number }[]> = {
      "/": [
        ...["bin", "boot", "dev", "etc", "home", "lib", "lib64", "proc", "root", "run", "sbin", "sys", "tmp", "usr", "var"].map((n) => ({ name: n, dir: true, exec: false, size: 4096 })),
        { name: "rates-api", dir: false, exec: true, size: 14_812_160 },
      ],
      "/etc": ["group", "hostname", "hosts", "nsswitch.conf", "os-release", "passwd", "resolv.conf"].map((n) => ({ name: n, dir: false, exec: false, size: 120 })).concat([{ name: "ssl", dir: true, exec: false, size: 4096 }]),
      "/home": [{ name: "nonroot", dir: true, exec: false, size: 4096 }],
      "/tmp": [],
      "/bin": [],
    };
    return tree[path.replace(/\/+$/, "") || "/"] ?? null;
  }
  const list = listDir(containerFs(id), path);
  return list ? list.map((e) => ({ name: e.name, dir: e.isDir, exec: e.mode.includes("x") && !e.isDir, size: e.size })) : null;
}

/** BusyBox's `ps` inside the container's process tree. */
function ps(id: string, strategy: DebugStrategy, toolbox: DebugToolbox) {
  const def = defOf(id);
  const user = def?.user ?? "root";
  const shell = strategy === "copy" ? "/.quayside-debug/busybox sh" : toolbox === "netshoot" ? "bash --norc" : "sh";
  return `PID   USER     TIME  COMMAND\r\n    1 ${user.padEnd(8)} 0:42 ${def?.command ?? "/init"}\r\n   14 root     0:00 ${shell}\r\n   21 root     0:00 ps\r\n`;
}

/** A pretend debug shell: BusyBox's prompt and a few commands that answer from the container. */
function debugShell(id: string, strategy: DebugStrategy, toolbox: DebugToolbox, send: (event: TerminalEvent) => void) {
  const def = defOf(id);
  const name = def?.name ?? id;
  const inToolbox = strategy === "toolbox";
  let cwd = inToolbox ? "/target" : (def?.workdir ?? "/");
  let line = "";
  const out = (data: string) => send({ kind: "data", data });
  const prompt = () => out(`${ESC}35mdebug${ESC}0m ${cwd} # `);
  const resolve = (p: string) => {
    const parts = (p.startsWith("/") ? p : `${cwd}/${p}`).split("/");
    const stack: string[] = [];
    for (const part of parts) {
      if (!part || part === ".") continue;
      if (part === "..") stack.pop();
      else stack.push(part);
    }
    return `/${stack.join("/")}`;
  };
  /** The container path behind a path in the shell: under /target in a toolbox. */
  const inContainer = (p: string) => (inToolbox ? (p === "/target" || p.startsWith("/target/") ? p.slice("/target".length) || "/" : null) : p);
  const ls = (args: string[]) => {
    const all = args.some((a) => a.startsWith("-") && a.includes("a"));
    const target = resolve(args.find((a) => !a.startsWith("-")) ?? ".");
    const path = inContainer(target);
    const toolboxRoot = inToolbox && target === "/" ? ["bin", "dev", "etc", "home", "lib", "proc", "root", "sys", "target", "tmp", "usr", "var"].map((n) => ({ name: n, dir: true, exec: false, size: 4096 })) : null;
    let list = toolboxRoot ?? (path ? entries(id, path) : null);
    if (!list) return `ls: ${target}: No such file or directory\r\n`;
    if (!inToolbox && path === "/" && all) list = [...list, { name: ".quayside-debug", dir: true, exec: false, size: 4096 }];
    const shown = list.filter((e) => all || !e.name.startsWith(".")).sort((a, b) => a.name.localeCompare(b.name));
    const color = (e: (typeof shown)[number]) => (e.dir ? `${ESC}1;34m${e.name}${ESC}0m` : e.name === "target" ? `${ESC}1;36m${e.name}${ESC}0m` : e.exec ? `${ESC}1;32m${e.name}${ESC}0m` : e.name);
    return `${shown.map(color).join("  ")}\r\n`;
  };
  const run = (command: string) => {
    const [cmd, ...args] = command.trim().split(/\s+/);
    switch (cmd) {
      case undefined:
      case "":
        return "";
      case "ls":
        return ls(args);
      case "pwd":
        return `${cwd}\r\n`;
      case "cd": {
        const target = resolve(args[0] ?? (inToolbox ? "/target" : "/"));
        const path = inContainer(target);
        if (!(inToolbox && target === "/") && !(path && entries(id, path))) return `sh: cd: can't cd to ${args[0]}: No such file or directory\r\n`;
        cwd = target;
        return "";
      }
      case "ps":
        return ps(id, strategy, toolbox);
      case "netstat":
        return `Active Internet connections (only servers)\r\nProto Recv-Q Send-Q Local Address           Foreign Address         State\r\ntcp        0      0 :::8080                 :::*                    LISTEN\r\n`;
      case "cat":
        if (args[0] && resolve(args[0]).endsWith("/etc/os-release")) return 'PRETTY_NAME="Distroless"\r\nNAME="Debian GNU/Linux"\r\nID="debian"\r\nVERSION_ID="12"\r\nHOME_URL="https://github.com/GoogleContainerTools/distroless"\r\n';
        return args[0] ? `cat: can't open '${args[0]}': No such file or directory\r\n` : "";
      case "wget":
      case "curl":
        return '{"status":"ok","rates":"fresh","updated":"2026-12-21T16:25:00Z"}\r\n';
      case "id":
        return "uid=0(root) gid=0(root) groups=0(root)\r\n";
      case "whoami":
        return "root\r\n";
      case "uname":
        return args.includes("-a") ? "Linux rates-api 6.6.87.2-microsoft-standard-WSL2 #1 SMP PREEMPT_DYNAMIC x86_64 GNU/Linux\r\n" : "Linux\r\n";
      case "env":
        return [`HOSTNAME=${name}`, "PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin" + (inToolbox ? "" : ":/.quayside-debug/bin"), ...(def?.env ?? [])].join("\r\n") + "\r\n";
      case "busybox":
        return args[0] === "--list" ? "[\r\n[[\r\nacpid\r\nadd-shell\r\naddgroup\r\nadduser\r\n…\r\n" : "BusyBox v1.37.0 (2024-09-26 21:31:42 UTC) multi-call binary.\r\n";
      case "df":
        return "Filesystem                Size      Used Available Use% Mounted on\r\noverlay                1006.9G     38.1G    917.5G   4% /\r\n";
      case "clear":
        return `${ESC}2J${ESC}H`;
      case "exit":
        window.setTimeout(() => send({ kind: "exit", code: Number(args[0] ?? 0) || 0 }), 50);
        return "";
      default:
        return `sh: ${cmd}: not found\r\n`;
    }
  };

  // What the docs screenshot shows: the container's files, its processes and what it listens on.
  const script = name === "rates-api" ? (inToolbox ? ["ls", "ps", "netstat -tln"] : ["ls -a /", "ps"]) : ["ps"];
  const timers: number[] = [];
  let delay = 160;
  prompt();
  for (const command of script) {
    timers.push(window.setTimeout(() => out(command), delay));
    delay += 90;
    timers.push(
      window.setTimeout(() => {
        out(`\r\n${run(command)}`);
        prompt();
      }, delay),
    );
    delay += 140;
  }
  return {
    write(data: string) {
      for (const ch of data) {
        if (ch === "\r") {
          const result = run(line);
          line = "";
          out(`\r\n${result}`);
          prompt();
        } else if (ch === "\x7f" || ch === "\b") {
          if (line) {
            line = line.slice(0, -1);
            out("\b \b");
          }
        } else if (ch === "\x03") {
          line = "";
          out("^C\r\n");
          prompt();
        } else if (ch >= " " || ch === "\t") {
          line += ch;
          out(ch);
        }
      }
    },
    close() {
      for (const t of timers) window.clearTimeout(t);
      // Closing kills the shell's process, which the engine reports as its end.
      send({ kind: "exit", code: null });
    },
  };
}

/** Toolbox images and the BusyBox download already on hand, so only the first shell pulls. */
const pulled = new Set<DebugToolbox>();
let downloaded = false;

const fail = (code: EngineErrorPayload["code"], message: string, detail: string | null = null): EngineErrorPayload => ({ code, message, detail });

export const handlers: Record<string, Handler> = {
  container_debug_options: (a) => options(a.engine as EngineKind, String(a.id)),
  container_debug_shell: (a) => {
    const engine = a.engine as EngineKind;
    const id = String(a.id);
    const strategy = a.strategy as DebugStrategy;
    const toolbox = (a.toolbox ?? "busybox") as DebugToolbox;
    const way = options(engine, id).ways.find((w) => w.strategy === strategy);
    if (!way || way.support !== "available") return Promise.reject(fail("unsupported", way && way.support === "unsupported" ? way.reason : "Choose Toolbox or Copy In."));
    const send = sender<TerminalEvent>(a.onEvent);
    const status = (text: string) => send({ kind: "status", text });
    const name = toolbox === "netshoot" ? "netshoot 0.17" : "BusyBox 1.37";
    const offline = is("offline") && strategy === "copy";
    const steps: (() => void)[] =
      strategy === "toolbox"
        ? pulled.has(toolbox)
          ? []
          : toolbox === "netshoot"
            ? [() => status(`Pulling ${name}: 41.3 of 158.2 MB`), () => status(`Pulling ${name}: 117.9 of 158.2 MB`), () => status(`Pulling ${name}: 158.2 of 158.2 MB`)]
            : [() => status(`Pulling ${name}: 0.9 of 2.2 MB`), () => status(`Pulling ${name}: 2.2 of 2.2 MB`)]
        : [...(downloaded ? [] : [() => status("Downloading BusyBox 1.37.0 for linux/amd64 (0.9 MB)…")]), ...(offline ? [] : [() => status("Copying BusyBox into /.quayside-debug…")])];
    const session: DebugSession = {
      strategy,
      toolbox: strategy === "toolbox" ? toolbox : null,
      filesAt: strategy === "toolbox" ? "/target" : "/",
      toolsAt: strategy === "toolbox" ? null : "/.quayside-debug",
      tools: strategy === "toolbox" ? name : "BusyBox 1.37.0",
      prepareMs: strategy === "toolbox" ? 410 : 290,
    };
    const GAP = 400 * pace;
    return job<DebugSession>(a.jobId as string | undefined, (resolve, reject) => {
      const timers: number[] = [];
      steps.forEach((step, i) => timers.push(window.setTimeout(step, 120 + i * GAP)));
      timers.push(
        window.setTimeout(
          () => {
            if (offline) {
              reject(fail("command", "Couldn't reach docker.io.", "error sending request for url (https://registry-1.docker.io/v2/library/busybox/blobs/sha256:c5d667da52f4bd7995a1024b423218afbb209f6cc465000d5141ced100827f4a): connection timed out"));
              return;
            }
            if (strategy === "toolbox") pulled.add(toolbox);
            else downloaded = true;
            terminals.get(String(a.sessionId))?.close();
            terminals.set(String(a.sessionId), debugShell(id, strategy, toolbox, send));
            resolve(session);
          },
          160 + steps.length * GAP,
        ),
      );
      return () => timers.forEach((t) => window.clearTimeout(t));
    });
  },
};
