// Alert rules on every log (docs/specs/log-alerts-everywhere.md): journeys for the flow runner
// (e2e/flows.mjs) and extra routes for the accessibility audit (e2e/a11y-demo.mjs).
//
// The rules live in the demo's alert fixture (demo/fixtures/features/w2-log-queries.ts). This
// feature's scenarios (demo/fixtures/features/log-alerts-everywhere.ts) say what rules on pods, dev
// containers and Kubernetes apps follow, seed their rules, and make a rule saved in a "-fired"
// scenario fire a moment later, as the backend's runner would.

const field = (name) => ({ role: "combobox", name: `Query logs for ${name}` });
const ruleQuery = { role: "combobox", name: "Lines to look for" };
const PAYMENTS = "#/apps/k8s/payments/payments?tab=logs";
const STOREFRONT = "#/apps/devcontainer/98d2827c1e55?tab=logs";
const LEDGER = "#/pods/ledger?tab=logs";
const at = (scenario) => `log-alerts-everywhere-${scenario}`;
const rules = { click: { role: "button", name: /^Rules/ } };

export const flows = [
  {
    id: "log-alerts-kube-rule-fires",
    title: "Make a rule on a Kubernetes app, see it follow the app's pods, and see it fire on the crash-looping worker",
    route: PAYMENTS,
    flags: ["log-alerts"],
    scenario: at("kube-fired"),
    steps: [
      { waitFor: { css: ".log-entry" } },
      { fill: field("payments"), value: "MemoryError" },
      rules,
      { expect: { role: "dialog", name: "Alert rules for the payments app" } },
      { expect: { text: /^A rule here follows every container in the app's pods on kind-quayside/ } },
      { expect: { text: /^No rules yet\./ } },
      { click: { role: "button", name: "New Rule" } },
      { expect: { role: "dialog", name: "New alert rule" } },
      { expect: ruleQuery, value: "MemoryError" },
      { fill: { label: "Name" }, value: "Worker crash" },
      { fill: { role: "textbox", name: "Lines" }, value: "2" },
      { expectIpc: { cmd: "log_alert_preview", args: { query: "MemoryError", when: { kind: "atLeast", count: 2, minutes: 5 } } } },
      { expect: { css: ".alert-preview", hasText: /^On the lines this tab holds/ } },
      { click: { role: "button", name: "Add Rule" } },
      { expectIpc: { cmd: "log_alert_save", args: { draft: { id: null, scope: { kind: "app", name: "k8s/payments/payments" }, query: "MemoryError", when: { kind: "atLeast", count: 2, minutes: 5 } } } } },
      { expect: { role: "dialog", name: "Alert rules for the payments app" } },
      { expect: { css: ".alert-rule", hasText: /At least 2 matches in 5 minutes of MemoryError on every container in the pods of payments/ } },
      { expect: { css: ".alert-rule-meta", hasText: "Following 2 containers in 2 pods on kind-quayside" } },
      { expect: { css: ".alert-rule[data-state=fired]", hasText: "Worker crash" }, timeout: 8_000 },
      { expect: { css: ".alert-firings", hasText: "2 lines matched MemoryError within 5 minutes on worker in pod worker-6c8d9e7f5-m4n5b." } },
      { shot: "fired" },
      { press: "Escape" },
      { expect: { css: ".logs-rules[data-fired]" } },
      // The insight names the pod and the container, and View Logs opens the app's Logs tab with the rule's query.
      { go: "#/ai" },
      { expect: { css: ".insight", hasText: "Worker crash fired on worker in pod worker-6c8d9e7f5-m4n5b" } },
      { click: { role: "link", name: "View Logs", within: { css: ".insight", hasText: "Worker crash" } } },
      { expectUrl: /#\/apps\/k8s\/payments\/payments\?tab=logs&q=MemoryError$/ },
      { expect: field("payments"), value: "MemoryError" },
    ],
  },
  {
    id: "log-alerts-kube-unreachable",
    title: "A rule on a Kubernetes app whose cluster can't be reached says so, follows nothing, and Settings says so too",
    route: PAYMENTS,
    flags: ["log-alerts"],
    scenario: at("kube-unreachable"),
    steps: [
      rules,
      { expect: { role: "dialog", name: "Alert rules for the payments app" } },
      { expect: { css: ".alert-rule[data-state=problem]", hasText: "Worker crash" } },
      { expect: { css: ".alert-rule .lamp", hasText: "Can't follow" } },
      { expect: { css: ".alert-rule-problem", hasText: /^Can't reach the cluster: Unable to connect to the server/ } },
      { expect: { css: ".alert-rule-meta", hasText: "Following" }, count: 0 },
      { expect: { role: "dialog", name: "Alert rules for the payments app" } },
      { shot: "unreachable" },
      { press: "Escape" },
      { go: "#/settings?section=log-alerts" },
      { expect: { css: ".settings-alert-rule", hasText: "Kubernetes app payments" } },
      { expect: { css: ".settings-alert-rule-problem", hasText: /^Can't reach the cluster/ } },
    ],
  },
  {
    id: "log-alerts-pod-rule-fires",
    title: "Make a rule on a Podman pod that covers each of its containers, and see it fire on one of them",
    route: LEDGER,
    flags: ["log-alerts"],
    scenario: at("pod-fired"),
    query: { engine: "podman" },
    steps: [
      { waitFor: field("ledger") },
      rules,
      { expect: { role: "dialog", name: "Alert rules for pod ledger" } },
      { expect: { text: /^A rule here covers every container in pod ledger, each read on its own, so service: matches a container's name/ } },
      { click: { role: "button", name: "New Rule" } },
      { fill: { label: "Name" }, value: "Ledger errors" },
      { fill: ruleQuery, value: "level>=error" },
      { fill: { role: "textbox", name: "Lines" }, value: "1" },
      { click: { role: "button", name: "Add Rule" } },
      { expectIpc: { cmd: "log_alert_save", args: { draft: { scope: { kind: "pod", name: "ledger" }, query: "level>=error", when: { kind: "atLeast", count: 1, minutes: 5 } } } } },
      { expect: { css: ".alert-rule", hasText: /of level>=error on every container in pod ledger/ } },
      { expect: { css: ".alert-rule-meta", hasText: "Following ledger-api and ledger-db" } },
      { expect: { css: ".alert-firings", hasText: "1 line matched level>=error within 5 minutes on ledger-api." }, timeout: 8_000 },
      { shot: "fired" },
      { press: "Escape" },
      { expect: { css: ".logs-rules", hasText: "1" } },
    ],
  },
  {
    id: "log-alerts-dev-rule-fires",
    title: "Make a rule on a dev container and see it fire on its container",
    route: STOREFRONT,
    flags: ["log-alerts"],
    scenario: at("dev-fired"),
    steps: [
      { waitFor: field("storefront") },
      rules,
      { expect: { role: "dialog", name: "Alert rules for the storefront dev container" } },
      { expect: { text: /^A rule here follows whichever container the dev container has, so it keeps working after Rebuild makes a new one/ } },
      { click: { role: "button", name: "New Rule" } },
      { fill: { label: "Name" }, value: "Compile errors" },
      { fill: ruleQuery, value: "level>=error" },
      { fill: { role: "textbox", name: "Lines" }, value: "2" },
      { click: { role: "button", name: "Add Rule" } },
      {
        expectIpc: {
          cmd: "log_alert_save",
          args: { draft: { scope: { kind: "devContainer", name: "storefront", folder: "C:\\Users\\dev\\src\\storefront", config: "C:\\Users\\dev\\src\\storefront\\.devcontainer\\devcontainer.json", key: "98d2827c1e55" } } },
        },
      },
      { expect: { css: ".alert-rule", hasText: /of level>=error on the storefront dev container/ } },
      { expect: { css: ".alert-rule-meta", hasText: "Following vigorous_hopper" } },
      { expect: { css: ".alert-firings", hasText: "2 lines matched level>=error within 5 minutes on vigorous_hopper." }, timeout: 8_000 },
    ],
  },
  {
    id: "log-alerts-dev-rule-survives-rebuild",
    title: "A dev container's rule follows the new container Rebuild makes, without being edited",
    route: STOREFRONT,
    flags: ["log-alerts"],
    scenario: at("dev"),
    timeout: 90_000,
    steps: [
      rules,
      { expect: { css: ".alert-rule", hasText: "Dev server errors" } },
      { expect: { css: ".alert-rule-meta", hasText: "Following vigorous_hopper" } },
      { press: "Escape" },
      { click: { role: "button", name: "Rebuild…" } },
      { click: { role: "button", name: "Rebuild", exact: true } },
      { waitFor: { role: "heading", name: "storefront is rebuilt" }, timeout: 15_000 },
      { click: { role: "button", name: "Done" } },
      { waitFor: { css: ".fact", text: /Container\s*eloquent_lovelace/i } },
      rules,
      { expect: { css: ".alert-rule-meta", hasText: "Following eloquent_lovelace" } },
      { expect: { css: ".alert-rule-meta", hasText: "vigorous_hopper" }, count: 0 },
      { expectIpc: { cmd: "log_alert_save", count: 0 } },
    ],
  },
  {
    id: "log-alerts-everywhere-off",
    title: "With the flag off there's no Rules button on a Kubernetes app's, a dev container's or a pod's logs, and nothing reads the rules",
    route: PAYMENTS,
    scenario: at("dev"),
    steps: [
      { waitFor: field("payments") },
      { expect: { role: "button", name: /^Rules/ }, count: 0 },
      { go: STOREFRONT },
      { waitFor: field("storefront") },
      { expect: { role: "button", name: /^Rules/ }, count: 0 },
      { expectIpc: { cmd: "log_alerts_list", count: 0 } },
      { go: `?engine=podman${LEDGER}` },
      { waitFor: field("ledger") },
      { expect: { role: "button", name: /^Rules/ }, count: 0 },
      { expectIpc: { cmd: "log_alerts_list", count: 0 } },
    ],
  },
  {
    id: "log-alerts-settings-every-kind",
    title: "Settings lists rules of every kind with what each watches, and Open Logs goes to the page it watches",
    route: "#/settings?section=log-alerts",
    flags: ["log-alerts"],
    scenario: at("kube"),
    steps: [
      { expect: { css: ".settings-alert-rule", hasText: "Kubernetes app payments" } },
      { expect: { css: ".settings-alert-rule", hasText: "App shop" } },
      { expect: { css: ".settings-alert-rule", hasText: "Container shop-worker-1" } },
      { click: { role: "button", name: "Open Logs", within: { css: ".settings-alert-rule", hasText: "Worker crash" } } },
      { expectUrl: /#\/apps\/k8s\/payments\/payments\?tab=logs&q=MemoryError(%20|\+)OR(%20|\+)OOMKilled$/ },
      { expect: field("payments"), value: "MemoryError OR OOMKilled" },
    ],
  },
  {
    id: "log-alerts-kube-small-window",
    title: "A Kubernetes app's rules and their firing fit the smallest window",
    route: PAYMENTS,
    flags: ["log-alerts"],
    scenario: at("kube"),
    viewport: { width: 960, height: 640 },
    steps: [
      rules,
      { expect: { css: ".alert-rule[data-state=fired]", hasText: "Worker crash" } },
      { expect: { css: ".alert-firings", hasText: "3 lines matched MemoryError OR OOMKilled within 10 minutes on worker in pod worker-6c8d9e7f5-m4n5b." } },
      {
        run: async ({ page }) => {
          const wide = await page.evaluate(() => [...document.querySelectorAll(".alert-rule, .alert-rule-list")].filter((el) => el.scrollWidth > el.clientWidth + 1).map((el) => el.className));
          if (wide.length) throw new Error(`These scroll sideways: ${wide.join(", ")}`);
        },
        title: "Nothing in the rules list scrolls sideways",
      },
      { shot: "small" },
    ],
  },
];

export const a11y = [
  { id: "logs-rules-kube", route: `?flags=log-alerts&scenario=${at("kube")}${PAYMENTS}`, steps: [{ wait: 600 }, rules, { wait: 300 }] },
  { id: "logs-rules-kube-unreachable", route: `?flags=log-alerts&scenario=${at("kube-unreachable")}${PAYMENTS}`, steps: [{ wait: 600 }, rules, { wait: 300 }] },
  {
    id: "logs-rule-editor-kube",
    route: `?flags=log-alerts&scenario=${at("kube-fired")}${PAYMENTS}`,
    steps: [{ wait: 600 }, rules, { click: { role: "button", name: "New Rule" } }, { wait: 500 }],
  },
  { id: "logs-rules-pod", route: `?flags=log-alerts&engine=podman${LEDGER}`, steps: [{ wait: 600 }, rules, { wait: 300 }] },
  { id: "logs-rules-dev", route: `?flags=log-alerts&scenario=${at("dev")}${STOREFRONT}`, steps: [{ wait: 600 }, rules, { wait: 300 }] },
  { id: "settings-log-alerts-every-kind", route: `?flags=log-alerts&scenario=${at("kube-unreachable")}#/settings?section=log-alerts` },
];
