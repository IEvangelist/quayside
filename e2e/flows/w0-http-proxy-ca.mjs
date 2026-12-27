// Settings > Network (docs/specs/w0-http-proxy-ca.md): end-to-end flows over the demo, and the
// states the accessibility audit visits. Scenarios come from demo/fixtures/features/w0-http-proxy-ca.ts.

const NETWORK = "#/settings?section=network";
const at = (scenario, route = NETWORK) => `?scenario=w0-http-proxy-ca-${scenario}${route}`;

/** Extra routes for e2e/a11y-demo.mjs, in its ROUTES shape. `--only settings-network` runs them all. */
export const a11y = [
  { id: "settings-network", route: NETWORK },
  { id: "settings-network-manual", route: at("manual") },
  { id: "settings-network-locked", route: at("locked") },
  { id: "settings-network-linux", route: `?os=linux${NETWORK}` },
  {
    id: "settings-network-test",
    route: at("intercepted"),
    steps: [{ wait: 600 }, { click: { role: "button", name: "Test", exact: true } }, { wait: 2200 }],
    probe: ".network-test",
  },
  {
    id: "settings-network-test-running",
    route: at("manual"),
    steps: [{ wait: 600 }, { click: { role: "button", name: "Test", exact: true } }, { wait: 700 }],
    probe: ".network-test",
  },
  { id: "settings-network-sign-in", route: at("manual"), steps: [{ wait: 600 }, { click: { role: "button", name: "Change Sign-In…" } }, { wait: 300 }] },
  { id: "settings-network-remove", route: at("manual"), steps: [{ wait: 600 }, { click: { role: "button", name: "Remove Contoso Build Mirror CA" } }, { wait: 300 }] },
];

/**
 * Journeys for the flow runner (e2e/flows.mjs, built by w0-test-perf-infra), in the shape its spec
 * describes: `go`, `click`, `type`, `press`, `wait`, `waitFor`, `expect`, `expectUrl`, `expectIpc`,
 * `shot` and `axe` steps.
 */
export const flows = [
  {
    id: "network-manual-proxy",
    title: "Find the proxy settings, save a manual proxy, see where the usual addresses go, then test it",
    route: NETWORK,
    steps: [
      { waitFor: { text: "connect directly" } },
      { expect: { text: "None yet." } },
      // Updates has a Manual choice too; searching leaves only the proxy's.
      { click: { role: "searchbox", name: "Search settings" } },
      { type: "proxy" },
      { click: { text: "Manual", exact: true } },
      { expect: { role: "button", name: "Save Proxy", state: "disabled" } },
      { click: { role: "textbox", name: "HTTP proxy" } },
      { type: "proxy.contoso.com:8080" },
      { click: { role: "button", name: "Test These Settings" } },
      { expectIpc: { command: "network_test", args: { settings: { mode: "manual", httpProxy: "proxy.contoso.com:8080" } } } },
      { waitFor: { text: "These settings aren't saved yet." } },
      { click: { role: "button", name: "Save Proxy" } },
      { waitFor: { text: "connect through proxy.contoso.com:8080" } },
      { expectIpc: { command: "network_save", args: { settings: { mode: "manual", httpProxy: "proxy.contoso.com:8080" } } } },
      { click: { role: "button", name: "Test", exact: true } },
      { waitFor: { text: "Connected: Quayside reaches Docker Hub, GitHub Container Registry and its updates." } },
      { expect: { role: "list", name: "Connection test steps" } },
      { shot: "network-manual-tested" },
      { axe: true },
    ],
  },
  {
    id: "network-unsupported-proxy",
    title: "A SOCKS proxy is refused with the reason",
    route: NETWORK,
    steps: [
      { click: { role: "searchbox", name: "Search settings" } },
      { type: "proxy" },
      { click: { text: "Manual", exact: true } },
      { click: { role: "textbox", name: "HTTP proxy" } },
      { type: "socks5://proxy.contoso.com:1080" },
      { click: { role: "button", name: "Save Proxy" } },
      { waitFor: { role: "alert", text: "SOCKS proxies aren't supported" } },
      { expect: { text: "connect directly" } },
    ],
  },
  {
    id: "network-intercepted",
    title: "A network that inspects HTTPS: the test names the certificate and adding it fixes the connection",
    route: NETWORK,
    scenario: "w0-http-proxy-ca-intercepted",
    steps: [
      { waitFor: { text: "which this computer doesn't trust" } },
      { expect: { text: "Not trusted" } },
      { click: { role: "button", name: "Test", exact: true } },
      { waitFor: { text: "Couldn't connect: registry-1.docker.io's certificate was signed by an authority this computer doesn't trust." } },
      { expect: { role: "button", name: "Add This Certificate", count: 2 } },
      { shot: "network-intercepted" },
      { click: { role: "button", name: "Add This Certificate" } },
      { expectIpc: { command: "network_cert_trust", args: { fingerprint: "88f6af03a968e5825d41ed496aced8e877fe454493675d2811cd22b6a6c9da86" } } },
      { waitFor: { text: "Added Contoso TLS Inspection Root" } },
      { click: { role: "button", name: "Test", exact: true } },
      { waitFor: { text: "Connected: Quayside reaches Docker Hub" } },
      { axe: true },
    ],
  },
  {
    id: "network-ntlm",
    title: "A proxy that wants Windows sign-in points at a relay",
    route: NETWORK,
    scenario: "w0-http-proxy-ca-ntlm",
    steps: [
      { click: { role: "button", name: "Test", exact: true } },
      { waitFor: { text: "asks for Windows sign-in (NTLM or Kerberos)" } },
      { expect: { role: "button", name: "Read About Relays" } },
    ],
  },
  {
    id: "network-sign-in",
    title: "Sign in to a proxy, then sign out",
    route: NETWORK,
    scenario: "w0-http-proxy-ca-locked",
    steps: [
      { click: { role: "button", name: "Sign In to Proxy…" } },
      { click: { role: "textbox", name: "User name" } },
      { type: "build-agent" },
      { click: { role: "textbox", name: "Password" } },
      { type: "not-a-real-password" },
      { click: { role: "button", name: "Save", exact: true } },
      { expectIpc: { command: "network_sign_in", args: { username: "build-agent" } } },
      { waitFor: { text: "Signed in as build-agent" } },
      { click: { role: "button", name: "Sign Out of Proxy" } },
      { expectIpc: { command: "network_sign_out" } },
    ],
  },
  {
    id: "network-locked",
    title: "A proxy the organization sets shows its lock and can't be changed",
    route: NETWORK,
    scenario: "w0-http-proxy-ca-locked",
    steps: [
      { expect: { text: "Set by your organization" } },
      { expect: { role: "radiogroup", name: "Proxy", state: "disabled" } },
      { expect: { role: "textbox", name: "HTTP proxy", state: "readonly" } },
    ],
  },
  {
    id: "network-linux-pac",
    title: "On Linux, PAC Script is unavailable and says why",
    route: NETWORK,
    os: "linux",
    steps: [
      { expect: { role: "radio", name: "PAC Script", state: "disabled" } },
      { expect: { text: "can't run proxy auto-config scripts on Linux yet" } },
    ],
  },
  {
    id: "network-remove-certificate",
    title: "Removing a certificate asks first, naming it",
    route: NETWORK,
    scenario: "w0-http-proxy-ca-manual",
    steps: [
      { expect: { text: "Expires soon" } },
      { click: { role: "button", name: "Remove Contoso Build Mirror CA" } },
      { expect: { role: "alertdialog", name: "Remove Contoso Build Mirror CA?" } },
      { click: { role: "button", name: "Remove", exact: true } },
      { expectIpc: { command: "network_cert_remove", args: { fingerprint: "3c1d0e5f7a2b9c8d4e6f1a0b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f" } } },
      { expect: { role: "button", name: "Remove Contoso Build Mirror CA", count: 0 } },
    ],
  },
];
