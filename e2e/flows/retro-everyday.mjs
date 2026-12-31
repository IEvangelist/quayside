// Running a container from Containers, the Run dialog's More Options and the command palette for
// everyday work (docs/specs/retro-0.12.md, retro-everyday). `?scenario=retro-everyday-empty` comes
// from demo/fixtures/features/retro-everyday.ts: no containers yet, with the usual images.

const CONTAINERS = "#/containers";
const NGINX = "#/images/nginx%3A1.29-alpine";
const PICKER = { role: "dialog", name: "Run a Container" };
const SEARCH = { role: "searchbox", name: "Search commands" };
const HERE = { role: "listbox", name: "On WSL Containers" };
const RUN = { role: "button", name: "Run Container" };
const MORE = { role: "button", name: /^More Options/ };
const NAME = { role: "textbox", name: "Name", exact: true };

/** The Run dialog's body holds everything without scrolling: 811px in a 448px frame at 960x640 before More Options. */
const fits = {
  title: "The Run dialog's body fits its frame without scrolling",
  run: async ({ page }) => {
    const [content, frame] = await page.evaluate(() => {
      const body = [...document.querySelectorAll("[role=dialog] .dialog-body")].pop();
      return [body.scrollHeight, body.clientHeight];
    });
    if (content > frame + 1) throw new Error(`The Run dialog's body is ${content}px of content in a ${frame}px frame.`);
  },
};

/** The palette's section headings in order. */
const firstSection = (title) => ({
  title: `The palette's first section is ${title}`,
  run: async ({ page }) => {
    const first = await page.locator(".palette-section-title").first().textContent();
    if (first !== title) throw new Error(`The palette's first section is "${first}", not "${title}".`);
  },
});

/**
 * The palette's list scrolls, but it isn't a tab stop: its search field moves through it by
 * aria-activedescendant. End from the field reaches the last command and scrolls it into view.
 */
const endReachesLast = {
  title: "End in the search field reaches the palette's last command and scrolls it into view",
  run: async ({ page }) => {
    await page.keyboard.press("End");
    await page.waitForTimeout(300);
    const at = await page.evaluate(() => {
      const list = document.querySelector(".palette-list");
      const items = [...list.querySelectorAll("[role=menuitem]")];
      const id = document.activeElement?.getAttribute("aria-activedescendant");
      const item = id ? document.getElementById(id) : null;
      const box = list.getBoundingClientRect();
      const row = item?.getBoundingClientRect();
      return {
        field: document.activeElement?.matches("input[type=search]") ? "search field" : (document.activeElement?.tagName ?? "nothing"),
        last: !!item && item === items.at(-1),
        scrolled: list.scrollTop > 0,
        shown: !!row && row.top >= box.top - 1 && row.bottom <= box.bottom + 1,
      };
    });
    if (at.field !== "search field") throw new Error(`Focus left the search field for ${at.field}.`);
    if (!at.last) throw new Error("End didn't reach the palette's last command.");
    if (!at.scrolled || !at.shown) throw new Error("The palette's last command isn't scrolled into view.");
  },
};

/** Extra routes for e2e/a11y-demo.mjs. `--only everyday` runs them all. */
export const a11y = [
  { id: "everyday-run-picker", route: CONTAINERS, steps: [{ wait: 600 }, { click: { role: "button", name: "Run…" } }, { wait: 600 }], probe: ".pull-picks" },
  { id: "everyday-run-picker-search", route: CONTAINERS, steps: [{ wait: 600 }, { click: { role: "button", name: "Run…" } }, { type: "redis", into: { role: "textbox", name: "Image" } }, { wait: 900 }], probe: ".pull-picks" },
  { id: "everyday-containers-empty", route: `?scenario=retro-everyday-empty${CONTAINERS}`, probe: ".empty" },
  { id: "everyday-run-dialog-more", route: NGINX, steps: [{ wait: 600 }, { click: { role: "button", name: /^Run/ } }, { wait: 400 }, { click: MORE }, { wait: 300 }], probe: ".run-more" },
  {
    id: "everyday-run-dialog-pulling",
    route: "#/images",
    steps: [{ wait: 600 }, { press: "Control+Shift+D" }, { type: "busybox:1.37", into: { role: "textbox", name: "Image" } }, { wait: 300 }, { click: { role: "button", name: "Pull and Run", exact: true } }, { wait: 600 }],
    probe: ".run-pull",
  },
  { id: "everyday-palette", route: CONTAINERS, steps: [{ wait: 600 }, { press: "Control+k" }, { wait: 500 }], probe: ".palette-list" },
  { id: "everyday-palette-prune", route: CONTAINERS, steps: [{ wait: 600 }, { press: "Control+k" }, { wait: 300 }, { type: "prune", into: SEARCH }, { wait: 400 }], probe: ".palette-list" },
];

export const flows = [
  {
    id: "run-from-containers",
    title: "Run a container from Containers: pick an image already here, name it, and run it",
    route: CONTAINERS,
    steps: [
      { click: { role: "button", name: "Run…" } },
      { expect: PICKER, timeout: 10_000 },
      { expect: { role: "option", within: HERE }, count: 6 },
      { expect: { role: "option", name: /^shop-worker:latest/, within: HERE } },
      { expect: { role: "radiogroup", name: "Search in" }, count: 0 },
      { shot: "picker" },
      { type: "nginx", into: { role: "textbox", name: "Image" } },
      { expect: { role: "option", within: HERE }, count: 1 },
      { click: { role: "option", name: /^nginx:1\.29-alpine/, within: HERE } },
      { expect: RUN },
      { expect: MORE, state: "collapsed" },
      { expect: { role: "button", name: "Add Variable" }, count: 0 },
      { fill: NAME, value: "web-try" },
      { shot: "run-dialog" },
      { click: RUN },
      { expectIpc: { cmd: "container_run", args: { engine: "wslc", spec: { image: "nginx:1.29-alpine", name: "web-try" } } } },
      { expect: { role: "alertdialog", name: "Started web-try" }, timeout: 10_000 },
    ],
  },
  {
    id: "run-from-empty-containers",
    title: "With no containers yet, Containers offers Run… and Templates; run one and it joins the list",
    route: CONTAINERS,
    scenario: "retro-everyday-empty",
    viewport: { width: 960, height: 640 },
    steps: [
      { expect: { role: "heading", name: "No containers yet" } },
      { expect: { role: "link", name: "Templates" } },
      { shot: "empty" },
      { click: { role: "button", name: "Run…", nth: "last" } },
      { expect: PICKER, timeout: 10_000 },
      { type: "redis", into: { role: "textbox", name: "Image" } },
      { click: { role: "option", name: /^redis:8-alpine/, within: HERE } },
      { expect: RUN },
      fits,
      { click: RUN },
      { expectIpc: { cmd: "container_run", args: { engine: "wslc", spec: { image: "redis:8-alpine" } } } },
      { expect: { role: "row", name: /^redis-/ }, timeout: 10_000 },
      { expect: { role: "heading", name: "No containers yet" }, count: 0 },
      { shot: "ran" },
    ],
  },
  {
    id: "empty-containers-templates",
    title: "With no containers yet, Templates on Containers opens the templates",
    route: CONTAINERS,
    scenario: "retro-everyday-empty",
    steps: [{ click: { role: "link", name: "Templates" } }, { expectUrl: "#/templates" }, { expect: { role: "heading", name: "Templates" } }],
  },
  {
    id: "run-picker-pull-and-run",
    title: "Run an image that isn't here: Pull and Run opens the Run dialog at once, and Run Container waits for the pull",
    route: CONTAINERS,
    timeout: 90_000,
    steps: [
      { click: { role: "button", name: "Run…" } },
      { expect: PICKER, timeout: 10_000 },
      { fill: { role: "textbox", name: "Image" }, value: "busybox:1.37" },
      { expect: { role: "option", within: HERE }, count: 0 },
      { click: { role: "button", name: "Pull and Run busybox:1.37" } },
      { expectIpc: { cmd: "image_pull", args: { engine: "wslc", reference: "busybox:1.37" } } },
      { expect: RUN },
      { expect: { role: "status", text: "Pulling the image. Run Container waits for it to finish." } },
      { shot: "pulling" },
      { click: RUN },
      { expect: { text: "Waiting for the pull to finish…" } },
      { expectIpc: { cmd: "container_run", count: 0 } },
      { expect: { role: "alertdialog", name: "Started busybox:1.37" }, timeout: 30_000 },
      { expectIpc: { cmd: "container_run", args: { spec: { image: "busybox:1.37" } } } },
    ],
  },
  {
    id: "pull-dialog-pull-and-run",
    title: "Pull and Run from the Pull dialog opens the Run dialog while the pull goes on in Activity",
    route: "#/images",
    timeout: 90_000,
    steps: [
      { press: "Control+Shift+D" },
      { expect: { role: "dialog", name: "Pull an Image" } },
      { fill: { role: "textbox", name: "Image" }, value: "busybox:1.37" },
      { expect: { role: "button", name: "Pull busybox:1.37" } },
      { click: { role: "button", name: "Pull and Run", exact: true } },
      { expectIpc: { cmd: "image_pull", args: { reference: "busybox:1.37" } } },
      { expect: RUN },
      { expect: { role: "status", text: "Pulled the image." }, timeout: 30_000 },
    ],
  },
  {
    id: "pull-toast-run",
    title: "Run a pulled image from the notification that says it's pulled",
    route: "#/images",
    timeout: 90_000,
    steps: [
      { press: "Control+Shift+D" },
      { fill: { role: "textbox", name: "Image" }, value: "busybox:1.37" },
      { click: { role: "button", name: "Pull busybox:1.37" } },
      { expect: { role: "alertdialog", name: "Pulled busybox:1.37" }, timeout: 30_000 },
      { click: { role: "button", name: "Run…", within: { role: "alertdialog", name: "Pulled busybox:1.37" } } },
      { expect: RUN },
      { expect: { text: "busybox:1.37", within: { role: "dialog" } } },
    ],
  },
  {
    id: "run-dialog-more-options",
    title: "The Run dialog shows Name and Ports and fits the smallest window; More Options holds the rest, and what's filled in stays when it closes",
    route: NGINX,
    viewport: { width: 960, height: 640 },
    steps: [
      { click: { role: "button", name: /^Run/ } },
      { expect: RUN },
      { expect: MORE, state: "collapsed" },
      { expect: { role: "radiogroup", name: "Restart policy" }, count: 0 },
      fits,
      { shot: "folded" },
      { click: MORE },
      { expect: MORE, state: "expanded" },
      { expect: { role: "radiogroup", name: "Restart policy" } },
      { click: { role: "button", name: "Add Variable" } },
      { fill: { role: "textbox", name: "Variable name 1", exact: true }, value: "NGINX_HOST" },
      { click: MORE },
      { expect: MORE, state: "collapsed" },
      { expect: { role: "textbox", name: "Variable name 1", exact: true } },
      { expect: { role: "radiogroup", name: "Restart policy" }, count: 0 },
      { shot: "kept" },
      { click: RUN },
      { expectIpc: { cmd: "container_run", args: { spec: (s) => s.env.length === 1 && s.env[0].key === "NGINX_HOST" && s.restart === "no" } } },
    ],
  },
  {
    id: "run-dialog-edit-shows-what-is-set",
    title: "Editing a container shows the sections it uses without opening More Options",
    route: "#/containers/shop-api-1",
    steps: [
      { click: { role: "button", name: "Edit…" } },
      { expect: { role: "button", name: "Apply Changes" } },
      { expect: { role: "textbox", name: "Variable name 1", exact: true } },
      { expect: { role: "radio", name: "Unless Stopped", exact: true }, state: "checked" },
      { expect: MORE, state: "collapsed" },
      { expect: { role: "button", name: "Add Volume" }, count: 0 },
      { shot: "edit" },
    ],
  },
  {
    id: "palette-everyday",
    title: "With nothing typed, the palette leads with containers, images and apps; typing prune finds the cleanups",
    route: CONTAINERS,
    viewport: { width: 960, height: 640 },
    steps: [
      { press: "Control+k" },
      { expect: { role: "menuitem", name: /^Open shop-api-1/ } },
      firstSection("Containers"),
      { expect: { role: "menuitem", name: /^Run shop-worker:latest…/ } },
      { expect: { role: "menuitem", name: /^Turn On/ }, count: 0 },
      { expect: { role: "menuitem", name: /^Launch / }, count: 0 },
      { shot: "empty" },
      endReachesLast,
      { type: "prune", into: SEARCH },
      { expect: { role: "menuitem", name: "Remove Unused Images…" } },
      { shot: "prune" },
      { click: { role: "menuitem", name: "Remove Unused Images…" } },
      { expectUrl: "#/storage" },
      { expect: { role: "alertdialog", name: /^Remove \d+ unused images?\?$/ } },
      { click: { role: "button", name: "Cancel" } },
      { expectIpc: { cmd: "prune", count: 0 } },
    ],
  },
  {
    id: "palette-container-commands",
    title: "Open a container's logs, restart it, and remove another, from the palette",
    route: CONTAINERS,
    steps: [
      { press: "Control+k" },
      { type: "logs of shop-api", into: SEARCH },
      { expect: { role: "menuitem", name: "View Logs of shop-api-1" }, attr: { "data-focused": true } },
      { press: "Enter" },
      { expectUrl: /#\/containers\/[0-9a-f]+\?tab=logs$/ },
      { press: "Control+k" },
      { type: "restart shop-api", into: SEARCH },
      { expect: { role: "menuitem", name: "Restart shop-api-1" }, attr: { "data-focused": true } },
      { press: "Enter" },
      { expectIpc: { cmd: "container_action", args: { action: "restart" } } },
      { press: "Control+k" },
      { type: "remove scratch", into: SEARCH },
      { expect: { role: "menuitem", name: "Remove scratchpad…" }, attr: { "data-focused": true } },
      { press: "Enter" },
      { expect: { role: "alertdialog", name: "Remove scratchpad?" } },
      { click: { role: "button", name: "Remove Container" } },
      { expectIpc: { cmd: "object_remove", args: { object: "container", force: false } } },
    ],
  },
  {
    id: "palette-labs-and-recent",
    title: "Labs switches join the palette once typed, and what ran from it leads it next time",
    route: CONTAINERS,
    steps: [
      { press: "Control+k" },
      { expect: { role: "menuitem", name: /^Open shop-/ } },
      { expect: { role: "menuitem", name: /^Turn On/ }, count: 0 },
      { type: "labs", into: SEARCH },
      { expect: { role: "menuitem", name: "Open Labs" }, attr: { "data-focused": true } },
      { expect: { role: "menuitem", name: /^Turn On/ }, count: { min: 1 } },
      { press: "Enter" },
      { expectUrl: "#/settings" },
      { press: "Control+k" },
      { expect: { role: "menuitem", name: "Open Labs" } },
      firstSection("Recent"),
    ],
  },
  {
    id: "palette-run-image",
    title: "Run an image here straight from the palette",
    route: CONTAINERS,
    steps: [
      { press: "Control+k" },
      { type: "run nginx", into: SEARCH },
      { expect: { role: "menuitem", name: /^Run nginx:1\.29-alpine…/ }, attr: { "data-focused": true } },
      { press: "Enter" },
      { expect: RUN },
      { expect: { text: "nginx:1.29-alpine", within: { role: "dialog" } } },
    ],
  },
];
