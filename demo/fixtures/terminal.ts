/** A pretend shell inside a container: a prompt, a few commands that answer from the container's files, and echo. */
import type { TerminalEvent } from "../../src/lib/api";
import { containerFs, listDir } from "./fs";
import { containerId, defOf } from "./world";
import { findImage } from "./images";

const ESC = "\x1b[";
const months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/** Open terminal sessions by id, so `terminal_write` and `terminal_close` reach any fixture's shell. */
export const terminals = new Map<string, { write(data: string): void; close(): void }>();

export function openTerminal(id: string, send: (event: TerminalEvent) => void) {
  const def = defOf(id);
  // A shell-less image (distroless): exec can't find sh, as the engine reports.
  if (def?.noShell) {
    const timer = window.setTimeout(() => send({ kind: "exit", code: 127 }), 80);
    return { write() {}, close: () => window.clearTimeout(timer) };
  }
  const user = def?.user && !/^\d+$/.test(def.user) ? def.user : "root";
  const host = containerId(def?.name ?? id).slice(0, 12);
  let cwd = def?.workdir ?? "/";
  let line = "";
  const fs = containerFs(id);
  const out = (data: string) => send({ kind: "data", data });
  const prompt = () => out(`${ESC}1;32m${user}@${host}${ESC}0m:${ESC}1;34m${cwd}${ESC}0m${user === "root" ? "#" : "$"} `);

  const resolve = (p: string) => {
    if (!p || p === ".") return cwd;
    const parts = (p.startsWith("/") ? p : `${cwd}/${p}`).split("/");
    const stack: string[] = [];
    for (const part of parts) {
      if (!part || part === ".") continue;
      if (part === "..") stack.pop();
      else stack.push(part);
    }
    return `/${stack.join("/")}`;
  };

  const ls = (args: string[]) => {
    const long = args.some((a) => a.startsWith("-") && a.includes("l"));
    const all = args.some((a) => a.startsWith("-") && a.includes("a"));
    const target = resolve(args.find((a) => !a.startsWith("-")) ?? "");
    const list = listDir(fs, target);
    if (!list) return `ls: ${target}: No such file or directory\r\n`;
    const entries = [...list].sort((a, b) => a.name.localeCompare(b.name));
    if (all && long) entries.unshift({ name: "..", kind: "directory", isDir: true, contents: "some", size: 4096, modified: entries[0]?.modified ?? null, mode: "drwxr-xr-x" }, { name: ".", kind: "directory", isDir: true, contents: "some", size: 4096, modified: entries[0]?.modified ?? null, mode: "drwxr-xr-x" });
    const color = (e: (typeof entries)[number]) => (e.isDir ? `${ESC}1;34m${e.name}${ESC}0m` : e.kind === "link" ? `${ESC}1;36m${e.name}${ESC}0m` : e.mode.includes("x") ? `${ESC}1;32m${e.name}${ESC}0m` : e.name);
    const shown = entries.filter((e) => all || !e.name.startsWith("."));
    if (!long) return `${shown.map(color).join("  ")}\r\n`;
    const owner = target.startsWith("/app") || target.startsWith("/home") || target.startsWith("/srv") ? user : "root";
    const rows = shown.map((e) => {
      const d = new Date((e.modified ?? 0) * 1000);
      const when = `${months[d.getMonth()]} ${String(d.getDate()).padStart(2)} ${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
      return `${e.mode} ${String(e.isDir ? 2 : 1).padStart(3)} ${owner.padEnd(8)} ${owner.padEnd(8)} ${String(e.isDir ? 4096 : e.size).padStart(9)} ${when} ${color(e)}`;
    });
    return `total ${Math.max(4, Math.round(shown.reduce((n, e) => n + e.size, 0) / 1024))}\r\n${rows.join("\r\n")}\r\n`;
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
        const target = resolve(args[0] ?? (user === "root" ? "/root" : `/home/${user}`));
        if (!listDir(fs, target)) return `sh: cd: can't cd to ${args[0]}: No such file or directory\r\n`;
        cwd = target;
        return "";
      }
      case "whoami":
        return `${user}\r\n`;
      case "hostname":
        return `${host}\r\n`;
      case "clear":
        return `${ESC}2J${ESC}H`;
      case "node":
        return args[0] === "--version" || args[0] === "-v" ? "v22.21.1\r\n" : "Welcome to Node.js v22.21.1.\r\n";
      case "python":
      case "python3":
        return args[0] === "--version" ? "Python 3.12.12\r\n" : "";
      case "uname":
        return args.includes("-a") ? `Linux ${host} 6.6.87.2-microsoft-standard-WSL2 #1 SMP PREEMPT_DYNAMIC x86_64 Linux\r\n` : "Linux\r\n";
      case "cat":
        if (args[0]?.endsWith("os-release")) return 'NAME="Alpine Linux"\r\nID=alpine\r\nVERSION_ID=3.22.2\r\nPRETTY_NAME="Alpine Linux v3.22"\r\n';
        if (args[0]?.endsWith("package.json")) return '{\r\n  "name": "shop-api",\r\n  "version": "2.4.0",\r\n  "type": "module",\r\n  "main": "dist/server.js"\r\n}\r\n';
        return args[0] ? `cat: can't open '${args[0]}': Permission denied\r\n` : "";
      case "env": {
        const image = findImage(def?.image);
        return [...(image?.def.config.env ?? []), `HOSTNAME=${host}`, `HOME=${user === "root" ? "/root" : `/home/${user}`}`].join("\r\n") + "\r\n";
      }
      case "ps":
        return `PID   USER     TIME  COMMAND\r\n    1 ${user.padEnd(8)} 0:00 ${def?.command ?? "sh"}\r\n   ${def?.service === "api" ? `7 ${user.padEnd(8)} 1:42 node dist/server.js\r\n   ` : ""}31 ${user.padEnd(8)} 0:00 /bin/sh\r\n   38 ${user.padEnd(8)} 0:00 ps\r\n`;
      case "df":
        return "Filesystem                Size      Used Available Use% Mounted on\r\noverlay                1006.9G     38.1G    917.5G   4% /\r\ntmpfs                    64.0M         0     64.0M   0% /dev\r\nshm                      64.0M         0     64.0M   0% /dev/shm\r\n";
      case "wget":
      case "curl":
        return '{"status":"ok","db":"fulfilled","cache":"fulfilled"}\r\n';
      case "free":
        return "              total        used        free      shared  buff/cache   available\r\nMem:        8150148     1162020     5671332        3664     1316796     6714284\r\nSwap:       2097152           0     2097152\r\n";
      case "exit":
        setTimeout(() => send({ kind: "exit", code: 0 }), 50);
        return "";
      default:
        return `sh: ${cmd}: not found\r\n`;
    }
  };

  const script = def?.service === "api" ? ["ls -la", "node --version", "wget -qO- localhost:3000/health"] : def?.service === "worker" ? ["ls -la worker", "python --version"] : def?.service === "db" ? ["ls /var/lib/postgresql/data"] : ["ls -la"];
  const timers: number[] = [];
  let delay = 120;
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
    },
  };
}

