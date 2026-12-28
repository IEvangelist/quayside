/**
 * Docker API pipes someone else holds (a security fix from a review, not a backlog spec; see
 * src-tauri/src/dockerapi/holder.rs). Every account on a Windows computer shares one set of pipe
 * names, so these scenarios have another account or a sandboxed program holding
 * `\\.\pipe\docker_engine` or `\\.\pipe\quayside-docker`: Settings > Docker API names it and warns,
 * Quayside serves its own endpoint on a fallback, and the AI page has the insight. The sentences
 * are the ones the backend writes. macOS and Linux have sockets in a private folder instead, so
 * there these scenarios change nothing.
 */
import type { DockerApiStatus, DockerEndpoint, PipeHolder } from "../../../src/lib/api";
import type { Insight } from "../../../src/lib/insights";
import { onLinux, onMac, scenario } from "../world";

const ID = "sec-dockerapi-pipe";

export const scenarios = {
  [`${ID}-squatted`]: "Another account on this PC holds both Docker pipes: Quayside serves on a fallback, and Settings and an insight warn.",
  [`${ID}-sandboxed`]: "A sandboxed program running as you holds Windows' default Docker pipe.",
  [`${ID}-podman`]: "Podman, running as you, serves Windows' default Docker pipe, so Quayside leaves it alone without a warning.",
};

const is = (name: string) => !onMac && !onLinux && scenario === `${ID}-${name}`;

const OWN = "\\\\.\\pipe\\quayside-docker";
const DEFAULT = "\\\\.\\pipe\\docker_engine";
const FALLBACK = `${OWN}-7c1e9a04d2b85f36a1e0c4d9b72f8e15`;
const ACCOUNT = "DEV-PC\\sam";
const PROGRAM = "helper.exe";
const dockerHost = (address: string) => `npipe://${address.replace(/\\/g, "/")}`;

const account: PipeHolder = { kind: "account", name: ACCOUNT };
const sandboxed: PipeHolder = { kind: "sandboxed", program: PROGRAM };
const accountWho = `Another account on this computer (${ACCOUNT})`;
const sandboxedWho = `A sandboxed program running as you (${PROGRAM})`;
const noContext = "Docker tools with no context reach that program, not Quayside or Docker Desktop.";

/** Quayside's own endpoint on its fallback, while the other account holds its pipe. */
const fallback = (): DockerEndpoint => ({
  address: FALLBACK,
  dockerHost: dockerHost(FALLBACK),
  state: "listening",
  reason: `${accountWho} holds ${OWN}, so Quayside serves here instead. Set DOCKER_HOST to this address, or use the quayside context.`,
  holder: account,
  warning: `${accountWho} holds ${OWN}, so Quayside serves on a pipe of its own instead. Docker tools with DOCKER_HOST set to ${OWN} reach that program, not Quayside. Use the quayside context, or sign the other account out.`,
});

const takenBy = (holder: PipeHolder, who: string, fix: string): DockerEndpoint => ({
  address: DEFAULT,
  dockerHost: dockerHost(DEFAULT),
  state: "taken",
  reason: `${who} holds this pipe. ${noContext}`,
  holder,
  warning: `${who} holds ${DEFAULT}. ${noContext} Use the quayside context, or ${fix}.`,
});

const podman = (): DockerEndpoint => ({
  address: DEFAULT,
  dockerHost: dockerHost(DEFAULT),
  state: "taken",
  reason: "Podman already serves this pipe, so Quayside leaves it alone.",
  holder: { kind: "yours", program: "Podman" },
  warning: null,
});

/** The demo's Docker API status with this feature's scenario applied (demo/fixtures/handlers.ts). */
export function withPipeHolders<T extends Pick<DockerApiStatus, "enabled" | "claimDefault" | "endpoints">>(status: T): T {
  if (!status.enabled) return status;
  const [own, ...rest] = status.endpoints;
  const claimed = status.claimDefault;
  if (is("squatted")) return { ...status, endpoints: [fallback(), ...(claimed ? [takenBy(account, accountWho, "sign the other account out")] : rest)] };
  if (is("sandboxed") && claimed) return { ...status, endpoints: [own, takenBy(sandboxed, sandboxedWho, `close ${PROGRAM}`)] };
  if (is("podman") && claimed) return { ...status, endpoints: [own, podman()] };
  return status;
}

const reasons = "It sees what they send, docker login passwords and build contexts included, and can answer in Quayside's place.";

function insight(address: string, title: string, detail: string, fix: string, evidence: string[]): Insight {
  return {
    id: `dockerPipeTaken:${address}`,
    kind: "dockerPipeTaken",
    severity: "warning",
    subject: { kind: "engine", id: "", name: "Docker API" },
    title,
    detail,
    recommendation: `Use the quayside context (docker context use quayside), which points at a pipe Quayside holds, or ${fix}. Quayside takes the pipe once it's free.`,
    evidence,
    action: { kind: "open", href: "/settings?section=docker-api", label: "Open Docker API Settings" },
  };
}

/** The insights these scenarios bring, on any engine (demo/fixtures/insights.ts). */
export function pipeInsights(): Insight[] {
  if (is("squatted")) {
    const evidence = (address: string) => [`Process 7312 serves ${address}`, `It runs as ${ACCOUNT}`];
    return [
      insight(
        DEFAULT,
        `Another account holds ${DEFAULT}`,
        `${accountWho} holds it, so Docker tools with no context reach that program instead of Quayside. ${reasons}`,
        "sign the other account out",
        evidence(DEFAULT),
      ),
      insight(
        OWN,
        `Another account holds ${OWN}`,
        `${accountWho} holds it, so Docker tools with DOCKER_HOST set to it reach that program instead of Quayside. ${reasons} Quayside serves on ${FALLBACK} instead, and the quayside context follows it.`,
        "sign the other account out",
        evidence(OWN),
      ),
    ];
  }
  if (is("sandboxed")) {
    return [
      insight(
        DEFAULT,
        `A sandboxed program holds ${DEFAULT}`,
        `${sandboxedWho} holds it, so Docker tools with no context reach that program instead of Quayside. ${reasons}`,
        `close ${PROGRAM}`,
        [`Process 9044 serves ${DEFAULT}`, `It runs as you, below Medium integrity: ${PROGRAM}`],
      ),
    ];
  }
  return [];
}
