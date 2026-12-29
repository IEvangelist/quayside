import { afterEach, describe, expect, it } from "vitest";
import { portUrl } from "../components/status";
import { webPorts } from "../lib/endpoints";
import { forwardedPort, latencyLamp, latencySentence, portHost, remoteSentence, setForwardedPorts, setPortHost, type RemoteView } from "../lib/remoteEngines";
import {
  connectionOf,
  defaultName,
  draftOf,
  fingerprintGroups,
  formFor,
  formProblems,
  hostKeyFile,
  hostProblem,
  nameProblem,
  parseTyped,
  portProblem,
  typedHasParts,
  userProblem,
  withTypedHost,
  type RemoteForm,
} from "../lib/remoteForm";
import { reportMarkdown } from "../lib/remoteReport";

const form = (patch: Partial<RemoteForm> = {}): RemoteForm => ({ ...formFor(null), ...patch });

const view = (patch: Partial<RemoteView> = {}): RemoteView => ({
  id: "3f9a0c1e",
  name: "build-box",
  kind: "docker",
  host: "build-box",
  user: "dev",
  port: null,
  identity: { kind: "agent" },
  socket: null,
  terminal: "quayside-build-box",
  addedMs: 0,
  label: "dev@build-box",
  info: { kind: "docker", displayName: "build-box", state: { kind: "ready", version: "27.3.1" }, executable: "ssh://dev@build-box", capabilities: [] },
  latency: null,
  checkedMs: 1,
  ...patch,
});

describe("what someone types as the host", () => {
  it("splits a pasted address into its user, host and port", () => {
    expect(parseTyped("ssh://dev@build-box:2222")).toEqual({ user: "dev", host: "build-box", port: 2222 });
    expect(parseTyped("  ops@10.0.0.42  ")).toEqual({ user: "ops", host: "10.0.0.42", port: null });
    expect(parseTyped("[fd00::5]:2200")).toEqual({ user: null, host: "fd00::5", port: 2200 });
    // A bare IPv6 address is all host: its colons aren't a port.
    expect(parseTyped("fe80::1")).toEqual({ user: null, host: "fe80::1", port: null });
    expect(parseTyped("ssh://build-box/var/run/docker.sock")).toEqual({ user: null, host: "build-box", port: null });
  });

  it("only rewrites the fields when the text carries more than a host", () => {
    expect(typedHasParts("build-box")).toBe(false);
    expect(typedHasParts("fe80::1")).toBe(false);
    expect(typedHasParts("build-box:2222")).toBe(true);
    expect(typedHasParts("[::1]:22")).toBe(true);
    expect(typedHasParts("dev@build-box")).toBe(true);
    expect(typedHasParts("SSH://build-box")).toBe(true);
  });

  it("keeps a user and port already typed when the pasted address has none", () => {
    expect(withTypedHost(form({ user: "dev", port: "2222" }), "ssh://build-box")).toMatchObject({ host: "build-box", user: "dev", port: "2222" });
    expect(withTypedHost(form({ user: "dev" }), "ops@gpu-lab:2200")).toMatchObject({ host: "gpu-lab", user: "ops", port: "2200" });
  });

  it("names an engine after its host's first label, or a whole IPv4 address", () => {
    expect(defaultName("build-box.lan")).toBe("build-box");
    expect(defaultName("10.0.0.42")).toBe("10.0.0.42");
    expect(defaultName("[fd00::5]")).toBe("remote");
    expect(defaultName("-odd host")).toBe("odd-host");
    expect(defaultName("")).toBe("remote");
  });
});

describe("checking the form", () => {
  it("says what's wrong with each field, in the backend's words", () => {
    expect(hostProblem("")).toBe("Enter the host's name or address.");
    expect(hostProblem("-oProxyCommand=calc")).toBe("A host can't start with a hyphen.");
    expect(hostProblem("build box")).toBe('"build box" isn\'t a host name. Use letters, digits, -, _ and dots, or an address.');
    expect(hostProblem("[fd00::5]")).toBeNull();
    expect(hostProblem("fd00::zz")).toBe('"fd00::zz" isn\'t an IPv6 address.');
    expect(userProblem("-l")).not.toBeNull();
    expect(userProblem("")).toBeNull();
    expect(portProblem("0")).toBe("Ports run from 1 to 65535.");
    expect(portProblem("22x")).toBe("Ports run from 1 to 65535.");
    expect(portProblem("65535")).toBeNull();
    expect(nameProblem("Build-Box", ["build-box"])).toBe("There's already a remote engine called Build-Box. Choose another name.");
    expect(nameProblem("a".repeat(41), [])).toBe("Keep the name to 40 characters.");
  });

  it("doesn't fault the name before there's a host, and asks for the key file it signs in with", () => {
    expect(formProblems(form(), [])).toEqual({ host: "Enter the host's name or address." });
    expect(formProblems(form({ host: "build-box", auth: "key" }), ["build-box"])).toEqual({
      key: "Choose the key file, or use the SSH agent.",
      name: "There's already a remote engine called build-box. Choose another name.",
    });
  });

  it("tests again only when the connection changes, not the name", () => {
    const before = connectionOf(form({ host: "build-box", user: "dev" }));
    expect(connectionOf(form({ host: "Build-Box", user: "dev", name: "renamed", named: true }))).toBe(before);
    expect(connectionOf(form({ host: "build-box", user: "ops" }))).not.toBe(before);
    expect(connectionOf(form({ host: "build-box", user: "dev", auth: "key", key: "C:\\keys\\id" }))).not.toBe(before);
  });

  it("sends what the backend reads: no empty strings, a number for the port", () => {
    expect(draftOf(form({ host: " gpu-lab ", user: " ", port: "2222", auth: "key", key: " /keys/id " }))).toEqual({
      name: "gpu-lab",
      kind: "docker",
      host: "gpu-lab",
      user: null,
      port: 2222,
      identity: { kind: "key", path: "/keys/id" },
    });
  });
});

describe("words and lamps", () => {
  it("shows the round trip with shape and words", () => {
    expect(latencyLamp(null)).toMatchObject({ tone: "idle", label: "Measuring", spin: true });
    expect(latencyLamp({ id: "a", ms: 2, reach: "near", atMs: 0, reason: null })).toMatchObject({ tone: "ok", label: "2 ms", filled: true });
    expect(latencyLamp({ id: "a", ms: 180, reach: "slow", atMs: 0, reason: null })).toMatchObject({ tone: "warn", label: "Slow, 180 ms" });
    expect(latencyLamp({ id: "a", ms: null, reach: "lost", atMs: 0, reason: "Timed out" })).toMatchObject({ tone: "danger", label: "No answer" });
    expect(latencySentence("gpu-lab", { id: "a", ms: 180, reach: "slow", atMs: 0, reason: null })).toBe("A round trip to gpu-lab takes 180 ms. Lists refresh more slowly at that distance.");
    expect(latencySentence("gpu-lab", { id: "a", ms: null, reach: "lost", atMs: 0, reason: "Timed out." })).toBe("gpu-lab didn't answer the last check. Timed out.");
  });

  it("describes an engine by where it is, then its version or why it isn't ready", () => {
    expect(remoteSentence(view())).toBe("dev@build-box · Docker Engine 27.3.1");
    expect(remoteSentence(view({ checkedMs: null, info: { ...view().info, state: { kind: "unreachable", version: null, reason: "Not checked yet." } } }))).toBe("dev@build-box · Docker Engine");
    expect(remoteSentence(view({ info: { ...view().info, state: { kind: "unreachable", version: null, reason: "Couldn't reach build-box." } } }))).toBe("dev@build-box · Couldn't reach build-box.");
  });

  it("groups a fingerprint in blocks to compare by eye, and points at the host's own key file", () => {
    expect(fingerprintGroups("SHA256:Zk3P9mWq7Lr2Vb8Nc4Xs1Ht6Jd0Fg5Ya9Ue2Oi7Ty3A")).toEqual(["SHA256:", "Zk3P9mWq", "7Lr2Vb8N", "c4Xs1Ht6", "Jd0Fg5Ya", "9Ue2Oi7T", "y3A"]);
    expect(hostKeyFile("ECDSA")).toBe("/etc/ssh/ssh_host_ecdsa_key.pub");
    expect(hostKeyFile("ED25519")).toBe("/etc/ssh/ssh_host_ed25519_key.pub");
  });

  it("writes a report whose fences hold output that has backticks of its own", () => {
    const markdown = reportMarkdown({
      target: "dev@build-box",
      kind: "docker",
      startedMs: 0,
      steps: [{ id: "connect", title: "SSH connects", status: "fail", summary: "Permission denied", explanation: null, evidence: [{ command: "ssh dev@build-box true", output: "```\nweird" }], elapsedMs: 240 }],
      verdict: { status: "fail", summary: "build-box turned the sign-in away.", fix: null, snippet: null, next: null },
      hostKey: null,
      version: null,
      latencyMs: null,
      socket: null,
      hostName: null,
    });
    expect(markdown).toContain("1. **SSH connects**: Failed. Permission denied (240 ms)");
    expect(markdown).toContain("   ````\n   $ ssh dev@build-box true\n   ```\n   weird\n   ````");
  });
});

describe("port links", () => {
  afterEach(() => setPortHost(null));

  it("go to the remote engine's host, and not at all for its loopback", () => {
    setPortHost("build-box.lan");
    expect(portHost("0.0.0.0")).toBe("build-box.lan");
    expect(portHost(null)).toBe("build-box.lan");
    expect(portHost("::")).toBe("build-box.lan");
    expect(portHost("127.0.0.1")).toBeNull();
    expect(portHost("::1")).toBeNull();
    expect(portHost("10.0.0.42")).toBe("10.0.0.42");
    setPortHost("fd00::5");
    expect(portHost("0.0.0.0")).toBe("[fd00::5]");
  });

  it("stay on localhost for engines on this computer", () => {
    expect(portHost("0.0.0.0")).toBe("localhost");
    expect(portHost("127.0.0.1")).toBe("localhost");
    expect(portHost("192.168.1.20")).toBe("192.168.1.20");
  });

  it("open a remote engine's forwarded port at localhost, by the address it's published on", () => {
    setPortHost("build-box.lan");
    setForwardedPorts([
      { hostIp: "0.0.0.0", hostPort: 8080, localPort: 8081 },
      { hostIp: "127.0.0.1", hostPort: 5000, localPort: 5000 },
    ]);
    const web = (hostIp: string | null, hostPort = 8080) => ({ hostIp, hostPort, containerPort: 80, protocol: "tcp" });
    // Docker lists 0.0.0.0 and :: for one port; Podman leaves the address empty.
    expect([portUrl(web("0.0.0.0")), portUrl(web("::")), portUrl(web(null))]).toEqual(["http://localhost:8081", "http://localhost:8081", "http://localhost:8081"]);
    expect(portUrl(web("127.0.0.1", 5000)), "the host's loopback, which only a forward reaches").toBe("http://localhost:5000");
    expect(portUrl(web("10.0.0.42")), "one address of the host isn't the forwarded one").toBe("http://10.0.0.42:8080");
    expect(webPorts([web("0.0.0.0")])[0]).toMatchObject({ address: "localhost:8081", check: "127.0.0.1:8081" });
    setPortHost(null);
    expect(forwardedPort("0.0.0.0", 8080), "an engine here has no forwards").toBeNull();
    setForwardedPorts([]);
  });
});
