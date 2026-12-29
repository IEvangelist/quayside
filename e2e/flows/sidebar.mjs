// The sidebar folds its groups, hides pages you don't use, and moves pages that don't fit the
// window into More, so it stays one screen tall as Quayside grows.
const workflows = { role: "button", name: "Workflows", exact: true };
const more = { role: "button", name: /^More, \d+ pages?$/ };

export const flows = [
  {
    id: "sidebar-fold-group",
    title: "Fold a sidebar group and open it again",
    route: "#/containers",
    steps: [
      { expect: workflows, attr: { "aria-expanded": "true" } },
      { click: workflows },
      { expect: workflows, attr: { "aria-expanded": "false" } },
      { expect: { css: '.nav-fold[data-nav-item="/explore"]' }, attr: { "data-folded": "true", inert: true } },
      { click: workflows },
      { expect: workflows, attr: { "aria-expanded": "true" } },
      { click: { role: "link", name: "Explore", exact: true } },
      { expectUrl: "#/explore" },
    ],
  },
  {
    id: "sidebar-fold-keeps-current-page",
    title: "A folded group still shows the page you're on",
    route: "#/containers",
    steps: [
      { click: { role: "button", name: "Engine", exact: true } },
      { expect: { css: '.nav-fold[data-nav-item="/containers"]' }, attr: { "data-folded": null } },
      { expect: { css: '.nav-fold[data-nav-item="/images"]' }, attr: { "data-folded": "true" } },
    ],
  },
  {
    id: "sidebar-hide-page",
    title: "Hide a page from the sidebar, reach it from More, and show it again",
    route: "#/containers",
    // Tall enough for every page, so More shows only for the hidden one.
    viewport: { width: 1600, height: 1000 },
    steps: [
      { click: { role: "link", name: "Explore", exact: true }, button: "right" },
      { click: { role: "menuitem", name: "Hide from Sidebar" } },
      { expect: { css: '.nav-groups [data-nav-item="/explore"]' }, count: 0 },
      { click: more },
      { click: { role: "menuitem", name: "Explore" } },
      { expectUrl: "#/explore" },
      { expect: more, attr: { "data-active": "true" } },
      { click: more },
      { click: { role: "menuitem", name: "Show Hidden Pages" } },
      { expect: { css: '.nav-groups [data-nav-item="/explore"]' }, count: 1 },
      { expect: more, count: 0 },
    ],
  },
  {
    id: "sidebar-overflow-more",
    title: "In the smallest window, pages that don't fit are one click away in More",
    route: "#/containers",
    viewport: { width: 960, height: 640 },
    steps: [
      { expect: { css: '.nav-groups [data-overflow][data-nav-item="/storage"]' }, count: 1 },
      { click: more },
      { click: { role: "menuitem", name: "Storage" } },
      { expectUrl: "#/storage" },
    ],
  },
];
