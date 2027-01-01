// New Dockerfile (docs/specs/dockerfile-editor.md, "New Dockerfile"): + on Builds asks where with the
// Save dialog, writes an empty file and opens it in the editor, ready to type in with completion.
// The demo's Save dialog answers C:\src\landing\Dockerfile (demo/fixtures/features/dockerfile-new.ts).

const PATH = "C:\\src\\landing\\Dockerfile";
const plus = { role: "button", name: "New Dockerfile", exact: true };
const editor = { css: ".cm-content" };
const workbench = new RegExp(`#/builds/dockerfile\\?path=${encodeURIComponent(PATH).replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}`);

export const flows = [
  {
    id: "dockerfile-new",
    title: "+ on Builds saves an empty Dockerfile and drops you into the editor, where completion helps write it",
    route: "#/builds",
    steps: [
      { click: plus },
      { expectIpc: { cmd: "plugin:dialog|save", args: { options: { title: "Save the new Dockerfile" } } } },
      { expectIpc: { cmd: "craft_dockerfile_create", args: { folder: "C:\\src\\landing", name: "Dockerfile" } } },
      { expectUrl: workbench },
      { expect: { role: "dialog" }, count: 0 },
      { expect: editor, state: "focused", timeout: 15_000 },
      { type: "FRO" },
      { expect: { role: "listbox", name: "Completions" } },
      { expect: { role: "option", name: /^FROM\b/ } },
      { shot: "editor" },
      { go: "#/builds" },
      { expect: { css: ".df-recent-item", nth: 0, text: "C:\\src\\landing" } },
    ],
  },
  {
    id: "dockerfile-new-palette",
    title: "New Dockerfile… in the command palette does the same from any page",
    route: "#/containers",
    steps: [
      { press: "Control+K" },
      { type: "new dockerfile" },
      { click: { role: "menuitem", name: "New Dockerfile…" } },
      { expectIpc: { cmd: "craft_dockerfile_create", args: { folder: "C:\\src\\landing", name: "Dockerfile" } } },
      { expectUrl: workbench },
    ],
  },
  {
    id: "dockerfile-new-existing",
    title: "Saving over a Dockerfile that's there opens it instead of writing over it",
    route: "#/builds",
    scenario: "dockerfile-new-existing",
    steps: [
      { click: plus },
      { waitFor: { text: "landing has Dockerfile already, so Quayside opened it" } },
      { expectUrl: workbench },
      { expect: { css: ".cm-content .cm-line", nth: 0, text: "FROM nginx:1.29-alpine" }, timeout: 15_000 },
    ],
  },
  {
    id: "dockerfile-new-error",
    title: "A folder Quayside can't write says why and stays on Builds",
    route: "#/builds",
    scenario: "dockerfile-new-error",
    steps: [
      { click: plus },
      { waitFor: { text: "Couldn't create Dockerfile" } },
      { expect: { text: "Quayside couldn't create Dockerfile: the device is not ready." } },
      { expectUrl: /#\/builds$/ },
    ],
  },
];
