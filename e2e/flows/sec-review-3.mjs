// Security review 3 (docs/specs/sec-review-3.md): what reaches this computer past the containers,
// named before an agent or Play Kube runs it, and offline bundles checked against the key the
// policy names. Scenarios come from demo/fixtures/features/sec-review-3.ts.

const ORG = "#/settings?section=organization";
const PUBLIC_KEY = "C:\\ProgramData\\Contoso\\quayside-bundle.pub";
const SIGN_KEY = "C:\\Users\\dev\\keys\\quayside-bundle.key";
/** A policy naming the key bundles must be signed with. */
const KEYED = { version: 1, bundles: { publicKey: PUBLIC_KEY } };
const reaching = { role: "group", name: "Reaches this computer" };
const plan = { role: "region", name: "What it makes" };
const PROBE_YAML = `apiVersion: v1
kind: Pod
metadata:
  name: probe
spec:
  hostNetwork: true
  containers:
    - name: tools
      image: docker.io/nicolaka/netshoot:v0.17
      securityContext:
        privileged: true
      volumeMounts:
        - name: root
          mountPath: /host
  volumes:
    - name: root
      hostPath:
        path: /
`;
const openInstall = [{ click: { role: "button", name: "Install from Offline Bundle…" } }, { click: { role: "button", name: "Choose Bundle…" } }];

/** Extra routes for e2e/a11y-demo.mjs. `--only sec-review-3` runs them all. */
export const a11y = [
  { id: "sec-review-3-agent-start", route: "?scenario=sec-review-3-agent-start#/apps", steps: [{ wait: 1200 }], probe: ".mcp-host" },
  {
    id: "sec-review-3-bundle-verified",
    route: `?scenario=sec-review-3-signed&policy=${encodeURIComponent(JSON.stringify(KEYED))}${ORG}`,
    steps: [{ wait: 600 }, { click: { role: "button", name: "Install from Offline Bundle…" } }, { wait: 300 }, { click: { role: "button", name: "Choose Bundle…" } }, { wait: 900 }],
    probe: ".org-signature",
  },
  {
    id: "sec-review-3-bundle-sign",
    route: `?policy=${encodeURIComponent(JSON.stringify(KEYED))}${ORG}`,
    // The pseudo mode renames the button, so it's found by its place.
    steps: [{ wait: 600 }, { click: { role: "button", name: "Create Offline Bundle…" } }, { wait: 600 }, { click: ".org-sign-key button" }, { wait: 300 }],
    probe: ".org-sign-key .mono",
  },
];

export const flows = [
  {
    id: "agent-start-reaches-this-computer",
    title: "An agent's start that reaches this computer lists each setting and is asked every time",
    route: "#/apps",
    scenario: "sec-review-3-agent-start",
    steps: [
      { expect: { role: "alertdialog", name: "Start monitor?" } },
      { expect: { text: "Visual Studio Code" } },
      { expect: { role: "listitem", within: reaching }, count: 3 },
      { expect: reaching, text: "agent runs privileged (privileged: true), with the host's devices and every capability." },
      { expect: reaching, text: "agent mounts C:\\Users\\dev\\.ssh, outside the app's folder, read-only." },
      { expect: reaching, text: "probe uses the host's network instead of its own (network_mode: host)." },
      { expect: { text: "Quayside asks every time an agent wants to reach this computer past its containers." } },
      { expect: { role: "button", name: "Allow for This Session" }, count: 0 },
      { expect: { role: "button", name: "Allow", exact: true } },
      { shot: "prompt" },
      { axe: { include: "[role=alertdialog]" } },
      { click: { role: "button", name: "Deny" } },
      { expectIpc: { cmd: "mcp_respond", args: { id: 31, decision: "deny" } } },
      { expect: { role: "alertdialog" }, count: 0 },
    ],
  },
  {
    id: "kube-play-reaches-this-computer",
    title: "Play Kube names each setting in the YAML that reaches this computer, and still plays it for you",
    route: "#/pods",
    query: { engine: "podman" },
    steps: [
      { click: { role: "button", name: "Play Kubernetes YAML…" } },
      { fill: { role: "textbox", name: "YAML" }, value: PROBE_YAML },
      { expect: plan, text: "Pod probe sets hostNetwork: true, which puts it on the host's network instead of its own." },
      { expect: plan, text: "Pod probe mounts the host folder / as root (hostPath)." },
      { expect: plan, text: "Container tools in Pod probe sets privileged: true, which gives it the host's devices and every capability." },
      { shot: "plan" },
      { expect: { role: "button", name: "Play", exact: true }, state: "enabled" },
      { click: { role: "button", name: "Play", exact: true } },
      { expectIpc: { cmd: "podman_kube_play", args: { engine: "podman" } } },
    ],
  },
  {
    id: "kube-play-example-stays-on-this-computer",
    title: "The example publishes its port on 127.0.0.1, so nothing in it reaches past its container",
    route: "#/pods",
    query: { engine: "podman" },
    steps: [
      { click: { role: "button", name: "Play Kubernetes YAML…" } },
      { click: { role: "button", name: "Use an Example" } },
      { expect: plan, text: "Makes 1 pod with 1 container." },
      { expect: { role: "list", name: "Ports hello publishes" }, text: /127\.0\.0\.1:8088/ },
      { expect: { text: "so other computers can reach it" }, count: 0 },
    ],
  },
  {
    id: "bundle-verified-with-the-organizations-key",
    title: "A bundle signed with the key the policy names shows it's checked, then installs",
    route: ORG,
    scenario: "sec-review-3-signed",
    policy: KEYED,
    steps: [
      { expect: { text: "Installs only bundles signed with the key your organization names:" } },
      { expect: { text: PUBLIC_KEY } },
      ...openInstall,
      { expectIpc: { cmd: "bundle_inspect" } },
      { expect: { text: "Signed with your organization's key" } },
      { expect: { text: "With key SHA-256 4f1c2a9be07d3356…, the one your organization's policy names." } },
      { shot: "verified" },
      { click: { role: "button", name: "Install", exact: true } },
      { expectIpc: { cmd: "bundle_install" } },
      { expect: { role: "alertdialog", name: "Installed the offline bundle" }, timeout: 20_000 },
    ],
  },
  {
    id: "bundle-unsigned-refused",
    title: "An unsigned bundle installs nothing where the policy names a key, and says why",
    route: ORG,
    policy: KEYED,
    steps: [
      ...openInstall,
      { expect: { role: "alert", text: "This bundle can't be installed" } },
      { expect: { text: "This bundle isn't signed, and your organization installs only bundles signed with its key (bundles.publicKey)." } },
      { expect: { role: "button", name: "Install", exact: true }, count: 0 },
      { expectIpc: { cmd: "bundle_install", count: 0 } },
    ],
  },
  {
    id: "bundle-signed-without-a-policy",
    title: "Without a policy, the review shows a signed bundle's key and an unsigned bundle as not signed",
    route: ORG,
    scenario: "sec-review-3-signed",
    steps: [
      ...openInstall,
      { expect: { text: "With key SHA-256 4f1c2a9be07d3356…. No policy here names a key to expect" } },
      { expect: { text: "Signed with your organization's key" }, count: 0 },
      { expect: { role: "button", name: "Install", exact: true }, state: "enabled" },
    ],
  },
  {
    id: "bundle-unsigned-without-a-policy",
    title: "An unsigned bundle says what its checksums show and what they don't",
    route: ORG,
    scenario: "sec-review-3-unsigned",
    steps: [
      ...openInstall,
      { expect: { text: "Not signed", within: { css: ".org-signature" } } },
      { expect: { text: "nothing shows who wrote the manifest" } },
      { expect: { role: "button", name: "Install", exact: true }, state: "enabled" },
    ],
  },
  {
    id: "bundle-create-signed",
    title: "Sign a bundle with the key the organization names as you make it",
    route: ORG,
    policy: KEYED,
    steps: [
      { click: { role: "button", name: "Create Offline Bundle…" } },
      { expect: { role: "dialog", name: "Create an Offline Bundle" } },
      { expect: { text: `Your organization installs only bundles signed with the key its policy names (${PUBLIC_KEY}). Choose its private key.` } },
      { click: { role: "button", name: "Sign with a Key…" } },
      { expectIpc: { cmd: "plugin:dialog|open", args: { options: { title: "Choose the private key to sign with" } } } },
      { expect: { text: SIGN_KEY } },
      { shot: "create" },
      { click: { role: "button", name: "Don't Sign" } },
      { expect: { text: SIGN_KEY }, count: 0 },
      { click: { role: "button", name: "Sign with a Key…" } },
      { click: { role: "button", name: "Create Bundle…" } },
      { expectIpc: { cmd: "bundle_create", args: { choices: { signKey: SIGN_KEY } } } },
      { expect: { role: "alertdialog", name: "Created and signed the offline bundle" }, timeout: 20_000 },
    ],
  },
];
