// Dates, lists and headings in every language, and demo fixes (docs/specs/retro-0.12.md#retro-text-and-demo):
// a page's heading keeps its glyph in German, a volume made in the demo shows in its list, and setting up
// Quayside's cluster on a computer with no kubectl ends with the context it added.

const HEADINGS = ["#/containers", "#/templates", "#/settings", "#/kubernetes", "#/sandboxes", "#/extensions"];

export const flows = [
  {
    id: "retro-headings-german",
    title: "In German, each page's heading keeps its sidebar glyph, Kubernetes, Sandboxes and Extensions included",
    route: "#/settings?section=appearance",
    steps: [
      { click: { role: "button", name: /Language$/ } },
      { click: { role: "option", name: /^Deutsch/ } },
      { expect: { css: "html" }, attr: { lang: "de" }, timeout: 10_000 },
      ...HEADINGS.flatMap((route) => [{ go: route }, { expect: { css: "h1.page-heading .page-heading-icon svg" } }]),
      { go: "#/containers" },
      { expect: { css: "h1.page-heading" }, text: "Container" },
      { shot: "containers" },
    ],
  },
  {
    id: "retro-volume-create",
    title: "A volume made on Volumes shows in the list",
    route: "#/volumes",
    steps: [
      { expect: { role: "row", name: /\bcache\b/ }, count: 0 },
      { click: { role: "button", name: "Create Volume", exact: true } },
      { expect: { role: "dialog", name: "Create a Volume" } },
      { fill: { label: "Name" }, value: "cache" },
      { press: "Enter", on: { role: "button", name: "Create Volume", exact: true } },
      { expectIpc: { cmd: "volume_create", args: { name: "cache" } } },
      { expect: { role: "dialog" }, count: 0 },
      { expect: { role: "row", name: /\bcache\b/ } },
    ],
  },
  {
    id: "retro-kube-setup-context",
    title: "After setting up Quayside's cluster on a computer with no kubectl, Kubernetes browses the new cluster through the quayside context it added",
    route: "#/settings?section=kubernetes",
    scenario: "kube-setup",
    steps: [
      { go: "#/kubernetes" },
      { expect: { role: "heading", name: "Set up Kubernetes" } },
      { go: "#/settings?section=kubernetes" },
      { click: { role: "button", name: "Set Up…", exact: true, within: { css: "#settings-kubernetes" } } },
      { press: "Enter", on: { role: "button", name: "Set Up", exact: true } },
      { waitFor: { role: "status", text: "Quayside's cluster is running" }, timeout: 15_000 },
      { press: "Enter", on: { role: "button", name: "Done" } },
      { go: "#/kubernetes" },
      { expect: { role: "heading", name: "Set up Kubernetes" }, count: 0 },
      { expectIpc: { cmd: "kube_kinds", args: { context: "quayside" } } },
      { go: "#/kubernetes?kind=nodes" },
      { waitFor: { role: "row", name: /quayside-k3s/ } },
      { expect: { role: "row", name: /kind-quayside/ }, count: 0 },
      { shot: "new-cluster" },
    ],
  },
];
