// List filters keep every key typed at full speed. The search text used to be read straight from
// the URL, which a navigation updates a moment after the keystroke, so fast typing lost keys.
export const flows = [
  {
    id: "list-filter-fast-typing",
    title: "A list filter keeps every key typed at full speed",
    route: "#/containers",
    steps: [
      { type: "shop-api", into: { role: "searchbox", name: "Filter containers" } },
      { expect: { role: "searchbox", name: "Filter containers" }, value: "shop-api" },
      { expectUrl: /[?&]q=shop-api(&|$)/ },
    ],
  },
  {
    id: "list-filter-fast-typing-images",
    title: "The images filter keeps every key too",
    route: "#/images",
    steps: [
      { type: "postgres:17", into: { role: "searchbox", name: "Filter images" } },
      { expect: { role: "searchbox", name: "Filter images" }, value: "postgres:17" },
      { expectUrl: /[?&]q=postgres%3A17(&|$)/ },
    ],
  },
  {
    id: "list-filter-from-link",
    title: "A link with a filter fills the field",
    route: "#/containers?q=shop",
    steps: [{ expect: { role: "searchbox", name: "Filter containers" }, value: "shop" }],
  },
];
