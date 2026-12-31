/**
 * The MCP gateway's pure helpers (src/lib/gateway.ts): lamps, the lines the AI page shows, the name
 * rule and the review's sentences, and the agent configuration with `--gateway`.
 */
import { describe, expect, it } from "vitest";
import { agentToolTitle } from "../lib/aiPage";
import { addSentences, askedSettings, catalogSize, defaultWay, missingValues, nameProblem, serverLamp, sourceLabelOf, toolsLine, type Setting, type Way } from "../lib/gateway";
import { mcpSnippet, vscodeInstallLink } from "../lib/mcpSetup";

const secret: Setting = { key: "env:API_KEY", label: "API_KEY", required: true, secret: true, folder: false, fixed: false, target: { kind: "env", name: "API_KEY" } };
const header: Setting = { key: "header:Authorization", label: "Authorization", required: true, secret: true, folder: false, fixed: false, target: { kind: "header", name: "Authorization", template: "Bearer {token}" } };
const variable: Setting = { key: "var:header:Authorization:token", label: "token for Authorization", required: true, secret: true, folder: false, fixed: false, target: { kind: "var", of: "header:Authorization", name: "token" } };
const fixed: Setting = { key: "env:PORT", label: "PORT", required: false, secret: false, folder: false, fixed: true, default: "8085", target: { kind: "env", name: "PORT" } };
const folder: Setting = { key: "arg:0", label: "Allowed directory", required: true, secret: false, folder: true, fixed: false, target: { kind: "arg", repeated: false } };

const npm: Way = { index: 0, source: { kind: "npm", package: "@scope/server", version: "1.2.3" }, settings: [secret], hosts: ["registry.npmjs.org", "api.example.com"], ignored: [], unsupported: null };
const remote: Way = { index: 1, source: { kind: "remote", url: "https://mcp.example.com/mcp" }, settings: [header, variable], hosts: [], ignored: [], unsupported: null };

describe("the MCP gateway's helpers", () => {
  it("gives every state a lamp with a word", () => {
    expect(serverLamp({ state: "running", remote: false })).toMatchObject({ tone: "ok", label: "Running" });
    expect(serverLamp({ state: "starting", remote: false })).toMatchObject({ tone: "info", label: "Starting", spin: true });
    expect(serverLamp({ state: "needsSecret", remote: false })).toMatchObject({ tone: "warn", label: "Needs a Secret" });
    expect(serverLamp({ state: "signIn", remote: true })).toMatchObject({ tone: "warn", label: "Needs Sign In" });
    expect(serverLamp({ state: "failed", remote: false })).toMatchObject({ tone: "danger", label: "Didn't Start" });
    expect(serverLamp({ state: "stopped", remote: false }).label).toBe("Stopped");
    expect(serverLamp({ state: "stopped", remote: true }).label).toBe("Not Connected");
    expect(serverLamp({ state: "off", remote: false })).toMatchObject({ tone: "idle", label: "Off" });
  });

  it("says how many tools agents get and what loading them costs", () => {
    expect(toolsLine({ tools: 0, toolsOn: 0, toolsKnown: false })).toBe("Tools known after its first start");
    expect(toolsLine({ tools: 16, toolsOn: 15, toolsKnown: true })).toBe("15 of 16 tools offered");
    expect(toolsLine({ tools: 3, toolsOn: 3, toolsKnown: true })).toBe("3 tools, all offered");
    expect(catalogSize({ catalogBytes: 9_830, toolsKnown: true })).toBe("9.8 kB of tools");
    expect(catalogSize({ catalogBytes: 0, toolsKnown: false })).toBeNull();
  });

  it("checks a toolset name as the backend does", () => {
    expect(nameProblem("github")).toBeNull();
    expect(nameProblem("brave-search-2")).toBeNull();
    expect(nameProblem("")).toMatch(/Give it a name/);
    expect(nameProblem("GitHub")).toMatch(/lowercase/);
    expect(nameProblem("2fast")).toMatch(/starting with a letter/);
    expect(nameProblem("trailing-")).toMatch(/lowercase/);
    expect(nameProblem("x".repeat(33))).toMatch(/32/);
    expect(nameProblem("github", ["github"])).toBe("There's already a server named github.");
  });

  it("asks only for settings you give, and names the required ones still empty", () => {
    expect(askedSettings([secret, header, variable, fixed, folder]).map((s) => s.key)).toEqual(["env:API_KEY", "var:header:Authorization:token", "arg:0"]);
    expect(missingValues([secret, folder], {}, {})).toEqual(["API_KEY", "Allowed directory"]);
    expect(missingValues([secret, folder], { "arg:0": "C:\\src" }, { "env:API_KEY": "  " })).toEqual(["API_KEY"]);
    expect(missingValues([secret], {}, {}, (key) => key === "env:API_KEY")).toEqual([]);
    expect(missingValues([fixed], {}, {})).toEqual([]);
  });

  it("starts on a way that runs on this computer, and says what adding it does", () => {
    expect(defaultWay({ ways: [remote, npm] })?.index).toBe(0);
    expect(defaultWay({ ways: [{ ...npm, unsupported: "No." }, remote] })?.index).toBe(1);
    expect(defaultWay({ ways: [{ ...npm, unsupported: "No." }] })).toBeNull();

    const isolated = addSentences({ isolating: { engine: "docker", isolation: "gvisor", runtime: "runsc", plain: null, unsupported: null } }, npm, "example", npm.hosts);
    expect(isolated.map((l) => l.kind)).toEqual(["kernel", "network", "starts", "secrets", "asks"]);
    expect(isolated[0].text).toBe("Quayside makes a sandbox for it on Docker Engine, with its own kernel through gVisor (runsc).");
    expect(isolated[1].text).toBe("It can reach registry.npmjs.org, api.example.com and nothing else.");
    expect(isolated[2].text).toContain("from npm @scope/server 1.2.3");

    const shared = addSentences({ isolating: { engine: "wslc", isolation: "plain", runtime: null, plain: "WSL Containers has no runtime that gives a container its own kernel.", unsupported: null } }, npm, "example", []);
    expect(shared[0].text).toBe("Quayside makes a sandbox for it on WSL Containers, on the engine's own kernel: WSL Containers has no runtime that gives a container its own kernel.");
    expect(shared[1].text).toBe("It can't reach the network.");

    const away = addSentences({ isolating: null }, remote, "docs", []);
    expect(away.map((l) => l.kind)).toEqual(["remote", "leaves", "secrets", "asks"]);
    expect(away[0].text).toContain("https://mcp.example.com/mcp when an agent first calls one of docs's tools");
    expect(sourceLabelOf(remote.source)).toBe("https://mcp.example.com/mcp");
  });

  it("names a gateway tool by its server in agent activity", () => {
    expect(agentToolTitle("github.create_issue")).toBe("Create issue on github");
    expect(agentToolTitle("restart_container")).toBe("Restart container");
  });

  it("adds --gateway to an agent's configuration while the gateway is on", () => {
    const exe = "C:\\Program Files\\Quayside\\quayside.exe";
    expect(JSON.parse(mcpSnippet("cli", exe, ["mcp", "--gateway"])).mcpServers.quayside.args).toEqual(["mcp", "--gateway"]);
    expect(JSON.parse(mcpSnippet("claude", exe)).mcpServers.quayside.args).toEqual(["mcp"]);
    const link = vscodeInstallLink(exe, false, ["mcp", "--gateway"]);
    expect(JSON.parse(decodeURIComponent(link.slice("vscode:mcp/install?".length))).args).toEqual(["mcp", "--gateway"]);
  });
});
