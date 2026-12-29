/**
 * Security review 3 (docs/specs/sec-review-3.md): what reaches this computer past the containers,
 * named before an agent runs it, and offline bundles checked against the key the policy names.
 *
 * `?scenario=sec-review-3-agent-start` has an agent waiting to start an app whose services run
 * privileged, add network capabilities and mount a folder outside the app. `?scenario=sec-review-3-signed`
 * picks a signed bundle in Install from an Offline Bundle, and `?scenario=sec-review-3-unsigned` an
 * unsigned one. A policy naming `bundles.publicKey`, such as
 * `?policy={"version":1,"bundles":{"publicKey":"C:\\ProgramData\\Contoso\\bundle.pub"}}`, checks the
 * signed bundle against that key and refuses any unsigned one. Play Kube names the settings that
 * reach the computer in any YAML; w2-podman-extras.ts reads them.
 */
import type { EngineErrorPayload, McpPrompt } from "../../../src/lib/api";
import type { BundleCreated, BundleView, OrgStatus } from "../../../src/lib/org";
import { pseudo } from "../../../src/lib/pseudo";
import type { Args, Handler } from "../plumbing";
import { policySection } from "../policy";
import { onLinux, onMac, scenario } from "../world";

const ID = "sec-review-3";
const is = (name: string) => scenario === `${ID}-${name}`;

export const scenarios = {
  [`${ID}-agent-start`]:
    "An agent asks to start an app whose services run privileged, add network capabilities and mount a folder outside the app: the request lists each one and offers no Allow for This Session.",
  [`${ID}-signed`]: "Install from an Offline Bundle picks a bundle signed with Contoso's key, checked against the key the policy names or shown by its fingerprint without one.",
  [`${ID}-unsigned`]: "Install from an Offline Bundle picks a bundle no one signed. With a policy naming bundles.publicKey, it's refused before its manifest is read.",
};

/** The SHA-256 of Contoso's bundle key, as `quayside bundle key` prints it. */
const FINGERPRINT = "4f1c2a9be07d3356a8e1b6c0d9f27a4483c5e1d0b97a26f3c4e8d1a05b6f7c92";
const posix = onMac || onLinux;
const SIGN_KEY = posix ? "/Users/dev/keys/quayside-bundle.key" : "C:\\Users\\dev\\keys\\quayside-bundle.key";
const KEY_DIALOG = "Choose the private key to sign with";
const APP = posix ? "/Users/dev/src/monitor" : "C:\\Users\\dev\\src\\monitor";
const SSH = posix ? "/Users/dev/.ssh" : "C:\\Users\\dev\\.ssh";

const fail = (message: string): Promise<never> => Promise.reject({ code: "invalidInput", message, detail: null } satisfies EngineErrorPayload);

/** `bundles.publicKey` as View Policy shows it: a path as it is, a key by its fingerprint. */
function policyKey(): string | null {
  const key = policySection("bundles")?.publicKey;
  if (typeof key !== "string" || !key.trim()) return null;
  return /^([A-Za-z]:[\\/]|\/|\\\\)/.test(key.trim()) ? key.trim() : `Ed25519 public key, SHA-256 ${FINGERPRINT.slice(0, 16)}…`;
}

/**
 * start_app with a Compose file whose services reach this computer, as the backend words it
 * (mcp/tools/stacks.rs). A network mode past the app's own networks is refused for agents
 * (sec-review-5), so it never shows here.
 */
const START: McpPrompt = {
  id: 31,
  client: "Visual Studio Code",
  tool: "start_app",
  title: "Start monitor?",
  detail: `Reads ${APP}${posix ? "/" : "\\"}compose.yaml and brings monitor up on WSL Containers: creates what's missing (2 services), recreates services whose configuration changed, and starts them. It may pull or build images the file names.`,
  destructive: false,
  engine: "wslc",
  expiresMs: Date.now() + 10 * 60_000,
  host: [
    "agent runs privileged (privileged: true), with the host's devices and every capability.",
    `agent mounts ${SSH}, outside the app's folder, read-only.`,
    "probe adds the capabilities NET_ADMIN, NET_RAW (cap_add).",
  ],
};

/** A handler's answer, sync or not, passed through `change`. */
const after =
  <T>(base: Handler, change: (value: T, args: Args) => T | Promise<T>): Handler =>
  (a) => {
    const result = base(a);
    return result instanceof Promise ? result.then((v) => change(v as T, a)) : change(result as T, a);
  };

export const dialogs: Record<string, () => unknown> = {
  [KEY_DIALOG]: () => SIGN_KEY,
  // The accessibility audit's pseudo mode asks with the title accented.
  [pseudo(KEY_DIALOG)]: () => SIGN_KEY,
};

export const wraps: Record<string, (base: Handler) => Handler> = {
  mcp_prompts: (base) => (a) => (is("agent-start") ? [START] : base(a)),
  org_status: (base) => after<OrgStatus>(base, (status) => ({ ...status, bundleKey: policyKey() })),
  bundle_inspect: (base) =>
    after<BundleView>(base, (view) => {
      const required = policyKey();
      if (is("signed")) return { ...view, signature: required ? { state: "verified", fingerprint: FINGERPRINT } : { state: "signed", fingerprint: FINGERPRINT } };
      if (required && view.signature.state === "unsigned") {
        return fail("This bundle isn't signed, and your organization installs only bundles signed with its key (bundles.publicKey). Ask whoever made it to sign it.");
      }
      return view;
    }),
  bundle_create: (base) => after<BundleCreated>(base, (created, a) => ({ ...created, signedWith: (a.choices as { signKey?: string | null } | undefined)?.signKey ? FINGERPRINT : null })),
};
