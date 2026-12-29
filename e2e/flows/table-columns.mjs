// Tables: a column dragged wider than its table's frame scrolls the frame sideways. TableFrame's own
// className used to replace React Aria's class, so the rule that lets a frame scroll never applied
// and whatever passed the frame's edge was cut off.

/** Measures the frame around a resizer after scrolling it as far right as it goes. */
function frameAround(resizer) {
  const frame = resizer.closest(".table-frame");
  if (!frame) return null;
  frame.scrollLeft = frame.scrollWidth;
  return { overflowX: getComputedStyle(frame).overflowX, scrollWidth: frame.scrollWidth, clientWidth: frame.clientWidth, scrollLeft: frame.scrollLeft };
}

export const flows = [
  {
    id: "table-column-wider-than-frame-scrolls",
    title: "A column dragged wider than its table scrolls the table sideways instead of cutting it off",
    route: "#/containers",
    viewport: { width: 1280, height: 800 },
    steps: [
      { expect: { role: "row", name: /shop-web-1/ } },
      {
        title: "Drag the first column's edge far past the table's right edge",
        run: async ({ page }) => {
          const resizer = page.locator(".react-aria-Column .column-resizer").first();
          const box = await resizer.boundingBox();
          if (!box) throw new Error("No column resizer showed in the Containers table.");
          const y = box.y + box.height / 2;
          await page.mouse.move(box.x + box.width / 2, y);
          await page.mouse.down();
          await page.mouse.move(box.x + 1600, y, { steps: 16 });
          await page.mouse.up();
          const frame = await resizer.evaluate(frameAround);
          if (!frame) throw new Error("The Containers table isn't in a table frame.");
          if (frame.scrollWidth <= frame.clientWidth) throw new Error(`The column didn't grow past the frame: ${JSON.stringify(frame)}`);
          if (!/auto|scroll/.test(frame.overflowX) || frame.scrollLeft === 0) throw new Error(`The frame cuts the wide table off instead of scrolling: ${JSON.stringify(frame)}`);
        },
      },
    ],
  },
];
