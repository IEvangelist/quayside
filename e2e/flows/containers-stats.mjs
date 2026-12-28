// The Containers list shows each running container's CPU and memory as they're sampled. React Aria
// keeps a table row's cells until the row's dependencies change, so a row that left one out showed
// what it read on its first render for as long as the page was open: "—" for CPU and memory, and no
// insight mark, since both arrive after the list.

/** The CPU column's text. Given `before`, it's false until the column shows a reading other than that. */
function cpuColumn(before) {
  const headers = [...document.querySelectorAll('[role="columnheader"]')].map((h) => (h.textContent ?? "").trim());
  const at = headers.findIndex((h) => h.startsWith("CPU"));
  const column = [...document.querySelectorAll('[role="row"]')]
    .slice(1)
    .map((row) => (row.querySelectorAll('[role="gridcell"], [role="rowheader"]')[at]?.textContent ?? "").trim())
    .join(" | ");
  if (before === undefined) return column;
  return /\d/.test(column) && column !== before ? column : false;
}

// The insight mark arrives after the list, so wait for it: a row with a mark is laid out differently.
export const a11y = [{ id: "containers-insight-mark", route: "#/containers", steps: [{ waitFor: ".insight-mark" }], probe: ".insight-mark" }];

export const flows = [
  {
    id: "containers-stats-update",
    title: "The Containers list's readings and insight marks arrive after the list, and readings change with each sample",
    route: "#/containers",
    // Wide enough that the CPU column isn't the one hidden to make room.
    viewport: { width: 1600, height: 900 },
    steps: [
      { expect: { role: "columnheader", name: "CPU" } },
      { expect: { role: "row", name: /shop-worker-1/ }, text: "Memory growing" },
      {
        title: "The first sample fills the CPU column, and the next one changes it",
        run: async ({ page }) => {
          const wait = async (before, failure) => {
            try {
              return await (await page.waitForFunction(cpuColumn, before, { timeout: 10_000 })).jsonValue();
            } catch {
              throw new Error(`${failure} in 10 s: ${await page.evaluate(cpuColumn, undefined)}`);
            }
          };
          const first = await wait("", "No CPU reading reached the list");
          await wait(first, "The CPU column didn't change");
        },
      },
    ],
  },
];