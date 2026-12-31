// Completion in the Dockerfile editor (docs/specs/dockerfile-editor.md, "Completion"): a base image
// from Docker Hub with its tag and digest, a signed-in private registry's repositories and tags,
// stages, variables and files in the build folder, registries that can't be reached, and the
// setting that keeps registries out of it.

const API = "#/builds/dockerfile?path=C%3A%5Csrc%5Cstorefront%5Capi%5CDockerfile";
const MONOLITH = "#/builds/dockerfile?path=C%3A%5Csrc%5Cmonolith%5CDockerfile";

const editor = { css: ".cm-content" };
const list = { role: "listbox", name: "Completions" };
const option = (name) => ({ role: "option", name });
const lastLine = { css: ".cm-content .cm-line", nth: "last" };

/** Puts the cursor at the end of the file, on the empty line after its last instruction. */
const atEnd = [{ expect: editor, timeout: 15_000 }, { click: editor }, { press: "Control+End" }];
/** Takes the selected suggestion. CodeMirror ignores Enter for 75 ms after a list opens, so an Enter
  * meant to end the line isn't taken as a choice; a person's Enter comes later than that. */
const take = [{ wait: 100 }, { press: "Enter" }];
/** Closes the list, then starts a new line, so Enter doesn't take a suggestion. */
const newLine = [{ press: "Escape" }, { press: "Enter" }];

export const flows = [
  {
    id: "dockerfile-completion-images",
    title: "Complete a base image from Docker Hub, then its tag and its digest",
    route: API,
    steps: [
      ...atEnd,
      { type: "FROM ngi" },
      { expect: list },
      // nginx is official and in Quayside's own list, so it comes first; Docker Hub adds what it found.
      { expect: option(/^nginx\b/), state: "selected" },
      { expect: option(/^nginxinc\/nginx-unprivileged\s*Docker Hub/) },
      { expectIpc: { cmd: "image_search", args: { source: "hub", query: "ngi" } } },
      { shot: "images" },
      ...take,
      { expect: lastLine, text: /^FROM nginx$/ },
      { type: ":" },
      // The engine's own tag first, then Docker Hub's, newest first, each with when it was pushed and its size.
      { expect: option(/^1\.29-alpine\s*On this engine/), state: "selected" },
      { expect: option(/^latest\s*\S.* · \d/) },
      { expectIpc: { cmd: "image_tags", args: { repository: "nginx" } } },
      { shot: "tags" },
      { type: "1.29.3" },
      { expect: option(/^1\.29\.3\b/), state: "selected" },
      ...take,
      { expect: lastLine, text: /^FROM nginx:1\.29\.3$/ },
      { type: "@" },
      { expect: option(/^sha256:/) },
      { expectIpc: { cmd: "registry_tag_details", args: { reference: "nginx:1.29.3" } } },
      { press: "Escape" },
      { expect: list, state: "hidden" },
    ],
  },
  {
    id: "dockerfile-completion-registry",
    title: "Complete an image from a registry you signed in to, and its tags",
    route: API,
    steps: [
      ...atEnd,
      { type: "FROM contosoreg" },
      { expect: option(/^contosoregistry\.azurecr\.io\/\s*Signed in/), state: "selected" },
      ...take,
      // Taking the host opens the list again with the registry's repositories.
      { expect: option(/^contosoregistry\.azurecr\.io\/contoso\/api\s*Signed in/), state: "selected" },
      { expectIpc: { cmd: "registry_catalog", args: { server: "contosoregistry.azurecr.io" } } },
      ...take,
      { type: ":" },
      { expect: option(/^1\.4\.2\b/) },
      { expect: option(/^pr-482\b/) },
      { expectIpc: { cmd: "image_tags", args: { repository: "contosoregistry.azurecr.io/contoso/api" } } },
      { shot: "registry-tags" },
    ],
  },
  {
    id: "dockerfile-completion-file",
    title: "Complete stages, flags, variables and a cache mount from what the file says",
    route: API,
    steps: [
      ...atEnd,
      { type: "FROM node:22 AS build" },
      ...newLine,
      { type: "ENV PORT=8080" },
      ...newLine,
      { type: "RUN echo $" },
      { expect: option(/^PORT\s*ENV, line 12/), state: "selected" },
      { expect: option(/^TARGETARCH\s*BuildKit, after ARG TARGETARCH/) },
      ...take,
      { expect: lastLine, text: /^RUN echo \$PORT$/ },
      ...newLine,
      { type: "FROM alpine" },
      ...newLine,
      { type: "COPY --" },
      { expect: option(/^--from=/) },
      { expect: option(/^--chown=/) },
      { type: "fr" },
      ...take,
      // --from= takes a stage or an image, and the stages above come first.
      { expect: option(/^build\s*Stage, line 11/), state: "selected" },
      ...take,
      { expect: lastLine, text: /^COPY --from=build$/ },
      ...newLine,
      { type: "RUN --mount=type=c" },
      { expect: option(/^cache\b/), state: "selected" },
      ...take,
      { type: ",target=" },
      // This stage starts from alpine, so apk's cache folder comes first.
      { expect: option(/^\/etc\/apk\/cache\s*apk's cache/), state: "selected" },
      { shot: "mount" },
    ],
  },
  {
    id: "dockerfile-completion-paths",
    title: "Complete COPY sources from the build folder, one folder at a time",
    route: MONOLITH,
    steps: [
      ...atEnd,
      ...newLine,
      { type: "COPY " },
      { expect: option(/^src\/$/) },
      // .dockerignore leaves these out, so they're marked and listed last.
      { expect: option(/^node_modules\/\s*Left out by \.dockerignore$/) },
      { expectIpc: { cmd: "craft_context_paths", args: { context: "C:\\src\\monolith", dir: "" } } },
      { shot: "paths" },
      { type: "sr" },
      { expect: option(/^src\/$/), state: "selected" },
      ...take,
      // A folder opens the list again with what's inside it.
      { expect: option(/^routes\/$/) },
      { expectIpc: { cmd: "craft_context_paths", args: { dir: "src" } } },
      { press: "Escape" },
      { expect: lastLine, text: /^COPY src\/$/ },
    ],
  },
  {
    id: "dockerfile-completion-offline",
    title: "Registries can't be reached: completion offers what it has and says which registry didn't answer",
    route: API,
    scenario: "dockerfile-completion-offline",
    steps: [
      ...atEnd,
      { type: "FROM ngi" },
      { expect: option(/^nginx\b/) },
      { expect: { css: ".cm-df-notice", text: "Docker Hub couldn't be reached or refused, so it adds nothing here." } },
      { expect: option(/^nginxinc/), count: 0 },
      { shot: "offline" },
      ...take,
      { type: ":" },
      // The engine's own tag still comes; Docker Hub's don't.
      { expect: option(/^1\.29-alpine\s*On this engine/) },
      { expect: option(/^latest\b/), count: 0 },
    ],
  },
  {
    id: "dockerfile-completion-off",
    title: "Turn registry suggestions off, and completion asks no registry",
    route: "#/settings?section=builds",
    steps: [
      { expect: { role: "switch", name: /^Suggest images from registries while you type/ }, state: "checked" },
      { click: { role: "switch", name: /^Suggest images from registries while you type/ }, force: true },
      { expect: { role: "switch", name: /^Suggest images from registries while you type/ }, state: "unchecked" },
      { go: API },
      ...atEnd,
      { type: "FROM ngi" },
      { expect: option(/^nginx\b/) },
      { wait: 700 },
      { expect: option(/^nginxinc/), count: 0 },
      { expectIpc: { cmd: "image_search", count: 0 } },
      ...take,
      { type: ":" },
      { expect: option(/^1\.29-alpine\s*On this engine/) },
      { wait: 500 },
      { expectIpc: { cmd: "image_tags", count: 0 } },
    ],
  },
];

export const a11y = [
  { id: "dockerfile-completion-settings", route: "#/settings?section=builds", steps: [{ wait: 600 }], probe: "#settings-builds" },
  // The list open on tags, with the detail panel beside the selected one, at every size and in forced colors.
  {
    id: "dockerfile-completion-list",
    route: API,
    steps: [{ wait: 1200 }, { click: ".cm-content" }, { press: "Control+End" }, { type: "FROM node" }, { press: "Escape" }, { wait: 900 }, { type: ":" }, { wait: 1200 }],
    probe: "[role=listbox]",
  },
];
