import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { describe, expect, it } from "vitest";
import { setVersion, withLockVersion } from "./version.mjs";

const root = new URL("../", import.meta.url);
const read = (path) => readFileSync(new URL(path, root), "utf8");
const FILES = ["package.json", "src-tauri/tauri.conf.json", "src-tauri/Cargo.toml", "server.json", "src-tauri/Cargo.lock", "CHANGELOG.md"];
const changedLines = (before, after) => {
  const old = before.split(/\r?\n/);
  return after.split(/\r?\n/).filter((line, i) => line !== old[i]);
};

/** A folder laid out like the repository, with copies of the files the script writes. */
function copyOfTheRepo() {
  // By its real path: macOS's temp folder is behind a symlink (/var -> /private/var), and Node runs
  // a script by its real path, so the script wouldn't take itself for the one being run.
  const dir = realpathSync(mkdtempSync(join(tmpdir(), "quayside-version-")));
  for (const file of [...FILES, "scripts/version.mjs"]) {
    mkdirSync(dirname(join(dir, file)), { recursive: true });
    copyFileSync(new URL(file, root), join(dir, file));
  }
  return dir;
}

describe("withLockVersion", () => {
  it("changes only the app crate's entry, not the workspace's other crates, in either line ending", () => {
    const lock = read("src-tauri/Cargo.lock").replace(/\r\n/g, "\n");
    for (const text of [lock, lock.replace(/\n/g, "\r\n")]) {
      const after = withLockVersion(text, "9.8.7");
      expect(changedLines(text, after)).toEqual(['version = "9.8.7"']);
      expect(/name = "quayside"\r?\nversion = "9\.8\.7"/.test(after)).toBe(true);
    }
  });

  it("refuses a lock file without the entry", () => {
    expect(() => withLockVersion('[[package]]\nname = "quayside-macros"\nversion = "0.1.0"\n', "9.8.7")).toThrow(/has no \[\[package\]\] entries named "quayside"/);
  });
});

describe("node scripts/version.mjs", () => {
  // Releases were cut with the script failing at Cargo.lock on PCs without cargo on PATH.
  it("sets every file, Cargo.lock included, with only node on PATH", () => {
    const dir = copyOfTheRepo();
    try {
      const before = Object.fromEntries(FILES.map((file) => [file, readFileSync(join(dir, file), "utf8")]));
      execFileSync(process.execPath, [join(dir, "scripts", "version.mjs"), "v9.8.7"], { env: { PATH: dirname(process.execPath), SystemRoot: process.env.SystemRoot ?? "" }, stdio: "pipe" });
      const after = (file) => readFileSync(join(dir, file), "utf8");
      expect(JSON.parse(after("package.json")).version).toBe("9.8.7");
      expect(JSON.parse(after("src-tauri/tauri.conf.json")).version).toBe("9.8.7");
      expect(JSON.parse(after("server.json")).version).toBe("9.8.7");
      expect(changedLines(before["src-tauri/Cargo.toml"], after("src-tauri/Cargo.toml"))).toEqual(['version = "9.8.7"']);
      expect(changedLines(before["src-tauri/Cargo.lock"], after("src-tauri/Cargo.lock"))).toEqual(['version = "9.8.7"']);
      expect(after("CHANGELOG.md")).toBe(before["CHANGELOG.md"]);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("changes no file when one of them can't take the version", () => {
    const dir = copyOfTheRepo();
    try {
      const lock = join(dir, "src-tauri", "Cargo.lock");
      writeFileSync(lock, "# empty\n");
      const before = readFileSync(join(dir, "package.json"), "utf8");
      expect(() => setVersion(dir, "9.8.7")).toThrow(/Cargo\.lock has no \[\[package\]\] entries named "quayside"/);
      expect(readFileSync(join(dir, "package.json"), "utf8")).toBe(before);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});
