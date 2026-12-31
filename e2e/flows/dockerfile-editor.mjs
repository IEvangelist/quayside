// The Dockerfile editor (docs/specs/dockerfile-editor.md, "The editor"): findings appear and go as
// you type, fixes made in the editor and taken back with Undo, Save with Ctrl+S, a file that
// changed on disk, Build… saving first, keyboard use, the smallest window, cards that move with the
// editor when the page above it changes, and the performance budgets on a 1,000-line Dockerfile.

const PATH = "C:\\src\\storefront\\api\\Dockerfile";
const DOCKERFILE = `#/builds/dockerfile?path=${encodeURIComponent(PATH)}`;
const LONG = `#/builds/dockerfile?path=${encodeURIComponent("C:\\src\\monolith\\Dockerfile")}`;
/** The shop's api/Dockerfile, whose longest RUN line is wider than the editor. */
const WIDE = `#/builds/dockerfile?path=${encodeURIComponent("C:\\Users\\dev\\src\\shop\\api\\Dockerfile")}`;
const EDITOR = { role: "textbox", name: "api/Dockerfile" };
const STATUS = { css: ".df-status" };
const TIP = { css: ".cm-tooltip-lint" };
const PANEL = { css: ".df-workspace" };
const SPLITTER = { role: "separator", name: "Panel height" };

/** Reloads the window, as closing Quayside and opening it again would. */
const reload = { title: "Reload the window", run: async ({ page }) => void (await page.reload()) };

/** How many of the editor's lines show, and how far the page scrolls past the window. */
const room = (page) =>
  page.evaluate(() => {
    const scroller = document.querySelector(".cm-scroller").getBoundingClientRect();
    const line = document.querySelector(".cm-line").getBoundingClientRect().height;
    const main = document.querySelector(".page").parentElement;
    const panel = document.querySelector(".df-panel").getBoundingClientRect();
    return { lines: scroller.height / line, overflow: main.scrollHeight - main.clientHeight, panelBottom: panel.bottom, mainBottom: main.getBoundingClientRect().bottom };
  });

/** Puts the cursor at the end of the line that holds `text`, after moving the pointer off any hover card. */
const toLine = (text) => [{ hover: { css: ".detail-crumbs" } }, { click: { css: ".cm-content .cm-line", hasText: text } }, { press: "End" }];

/** Rests the pointer on the problem marked in the line that holds `text`, at its right end, until its card shows. */
const problemCard = (text) => ({
  title: `Rest the pointer on the problem in "${text}" until its card shows`,
  run: async ({ page }) => {
    const range = page.locator(".cm-line", { hasText: text }).locator(".cm-lintRange").first();
    for (let i = 0; i < 8; i++) {
      const box = await range.boundingBox();
      if (!box) throw new Error(`There's no problem marked in the line "${text}".`);
      await page.mouse.move(box.x + box.width - 6 - i, box.y + box.height / 2, { steps: 2 });
      try {
        await page.locator(".cm-tooltip-lint").waitFor({ state: "visible", timeout: 1000 });
        return;
      } catch {
        await page.mouse.move(0, 0);
      }
    }
    throw new Error(`The card for the problem in "${text}" didn't show.`);
  },
});

/** The median of how long each keystroke on the current line takes to paint, in ms. */
async function keystrokes(page, count) {
  const times = [];
  for (let i = 0; i < count; i++) {
    await page.evaluate(() => {
      window.__dfPaint = new Promise((resolve) => {
        let start = 0;
        document.addEventListener("keydown", () => (start = performance.now()), { capture: true, once: true });
        const observer = new MutationObserver(() => {
          if (!start) return;
          observer.disconnect();
          // The second frame starts once the first, which has the new character, is painted.
          requestAnimationFrame(() => requestAnimationFrame(() => resolve(performance.now() - start)));
        });
        observer.observe(document.querySelector(".cm-content"), { childList: true, subtree: true, characterData: true });
      });
    });
    await page.keyboard.press("x");
    times.push(await page.evaluate(() => window.__dfPaint));
  }
  times.sort((a, b) => a - b);
  return times[Math.floor(times.length / 2)];
}

export const flows = [
  {
    id: "dockerfile-editor-edit",
    title: "Fix a finding in the editor, undo and redo it, fix another by typing, then save with Ctrl+S",
    route: DOCKERFILE,
    steps: [
      { expect: EDITOR },
      { expect: STATUS, text: "1 problem, 7 warnings, 3 notes" },
      problemCard("WORKDIR app"),
      { expect: TIP, text: "WORKDIR is a relative path" },
      { shot: "finding" },
      { click: { role: "button", name: "Fix: WORKDIR is a relative path", within: TIP } },
      { expectIpc: { cmd: "craft_dockerfile_fix_text", args: { path: PATH, fixes: ["relative-workdir:3"], writeIgnore: false } } },
      { expect: EDITOR, text: "WORKDIR /app" },
      { expect: STATUS, text: "1 problem, 6 warnings" },
      { expect: { role: "button", name: "Undo", within: STATUS } },
      { expect: { role: "button", name: "Save" }, attr: { "data-unavailable": null } },
      { focus: EDITOR },
      { press: "Control+z" },
      { expect: EDITOR, text: "WORKDIR app" },
      { expect: { role: "button", name: "Undo", within: STATUS }, count: 0 },
      { expect: STATUS, text: "1 problem, 7 warnings" },
      { press: "Control+y" },
      { expect: EDITOR, text: "WORKDIR /app" },
      { expect: STATUS, text: "Unsaved changes" },
      ...toLine("CMD npm start"),
      { press: "Shift+Home" },
      { type: 'CMD ["npm","start"]' },
      { expect: STATUS, text: "1 problem, 5 warnings" },
      { expectIpc: { cmd: "craft_dockerfile_check_text", args: { path: PATH, text: (t) => typeof t === "string" && t.includes('CMD ["npm","start"]') } } },
      { shot: "edited" },
      { press: "Control+s" },
      { expectIpc: { cmd: "craft_dockerfile_save", args: { path: PATH, overwrite: false, text: (t) => typeof t === "string" && t.includes("WORKDIR /app") && t.includes('CMD ["npm","start"]') } } },
      { expect: { css: ".df-status-unsaved" }, count: 0 },
      { expect: { role: "button", name: "Save" }, attr: { "data-unavailable": "" } },
    ],
  },
  {
    id: "dockerfile-editor-undo-panel",
    title: "Fix a finding from the Findings tab and take it back with Ctrl+Z while the panel keeps focus, then fix it again and take it back with the status row's Undo",
    route: `${DOCKERFILE}&tab=findings`,
    steps: [
      { expect: EDITOR },
      { expect: STATUS, text: "1 problem, 7 warnings, 3 notes" },
      { click: { role: "button", name: "Fix: WORKDIR is a relative path", within: { css: ".df-findings-panel" } } },
      { expect: EDITOR, text: "WORKDIR /app" },
      { expect: { role: "button", name: "Undo", within: STATUS } },
      { focus: { css: ".df-finding-row", hasText: "CMD uses shell form" } },
      { press: "Control+z" },
      { expect: EDITOR, text: "WORKDIR app" },
      { expect: STATUS, text: "1 problem, 7 warnings, 3 notes" },
      { expect: { css: ".df-finding-row", hasText: "CMD uses shell form" }, state: "focused" },
      { click: { role: "button", name: "Fix: WORKDIR is a relative path", within: { css: ".df-findings-panel" } } },
      { expect: EDITOR, text: "WORKDIR /app" },
      { click: { role: "button", name: "Undo", within: STATUS } },
      { expect: EDITOR, text: "WORKDIR app" },
      { expect: EDITOR, state: "focused" },
      { expect: { role: "button", name: "Undo", within: STATUS }, count: 0 },
    ],
  },
  {
    id: "dockerfile-editor-explain-skip",
    title: "Explain a finding from the editor, then skip its BuildKit check in the file",
    route: DOCKERFILE,
    steps: [
      { expect: EDITOR },
      problemCard("CMD npm start"),
      { click: { role: "button", name: "Explain: CMD uses shell form", within: TIP } },
      { expect: { role: "tab", name: /^Findings/ }, state: "selected" },
      { expect: { css: ".df-finding-row[data-selected]" }, text: "CMD uses shell form" },
      { expect: { role: "heading", name: "CMD uses shell form" } },
      { hover: { role: "heading", name: "api/Dockerfile" } },
      problemCard("CMD npm start"),
      { click: { role: "button", name: "Skip This Check: CMD uses shell form", within: TIP } },
      { expect: EDITOR, text: "# check=skip=JSONArgsRecommended" },
      { expect: { css: ".df-finding-row", hasText: "CMD uses shell form" }, count: 0 },
      { expect: STATUS, text: "1 problem, 6 warnings" },
    ],
  },
  {
    id: "dockerfile-editor-keyboard",
    title: "Use the editor from the keyboard: problems with F8, an instruction's help, go to a line, format, find, comment, and Escape then Tab to leave",
    route: DOCKERFILE,
    steps: [
      { expect: EDITOR },
      { focus: EDITOR },
      { press: "F8" },
      { expect: { css: ".page [role=status].visually-hidden" }, text: "on line 2, 1 of 11" },
      { expect: { css: ".cm-df-card" }, text: /The image runs as root/ },
      { press: "Control+." },
      {
        title: "Ctrl+. puts focus on the card's first button",
        run: async ({ page }) => {
          for (let i = 0; i < 20; i++, await page.waitForTimeout(50)) if (await page.evaluate(() => !!document.activeElement?.closest(".cm-df-card") && document.activeElement?.tagName === "BUTTON")) return;
          throw new Error("Ctrl+. didn't move focus to the card's buttons.");
        },
      },
      { press: "Escape" },
      { expect: { css: ".cm-df-card" }, count: 0 },
      { expect: EDITOR, state: "focused" },
      { press: "F8" },
      { expect: { css: ".page [role=status].visually-hidden" }, text: "on line 2, 2 of 11" },
      { press: "Shift+F8" },
      { expect: { css: ".page [role=status].visually-hidden" }, text: "on line 2, 1 of 11" },
      { press: "Control+Shift+Space" },
      { expect: { css: ".cm-df-help" }, text: "Starts a build stage" },
      { expect: { css: ".page [role=status].visually-hidden" }, text: "FROM: Starts a build stage" },
      { shot: "help" },
      { press: "Escape" },
      { expect: { css: ".cm-df-help" }, count: 0 },
      { press: "Control+g" },
      { type: "9" },
      { press: "Enter" },
      { expect: STATUS, text: "Ln 9, Col 1" },
      { press: "Shift+End" },
      { type: "expose 3000   " },
      { press: "Shift+Alt+F" },
      { expect: EDITOR, text: "EXPOSE 3000" },
      { expect: { css: ".page [role=status].visually-hidden" }, text: "Formatted the Dockerfile." },
      { press: "Control+f" },
      { expect: { role: "textbox", name: "Find" }, state: "focused" },
      { expect: { role: "dialog", name: "Keyboard Shortcuts" }, count: 0 },
      { type: "npm" },
      { press: "Escape" },
      { press: "Control+/" },
      { expect: { role: "dialog", name: "Keyboard Shortcuts" }, count: 0 },
      { expect: EDITOR, text: "# EXPOSE 3000" },
      { press: "Escape" },
      { press: "Tab" },
      { expect: SPLITTER, state: "focused" },
      { press: "Tab" },
      { expect: { role: "tab", name: /^Findings/ }, state: "focused" },
    ],
  },
  {
    id: "dockerfile-editor-conflict",
    title: "Save over a change made on disk meanwhile: compare, then overwrite",
    route: DOCKERFILE,
    scenario: "dockerfile-editor-changed",
    steps: [
      { expect: EDITOR },
      ...toLine("EXPOSE 3000"),
      { type: " 8080" },
      { expect: STATUS, text: "Unsaved changes" },
      { press: "Control+s" },
      { expectIpc: { cmd: "craft_dockerfile_save", args: { path: PATH, overwrite: false } } },
      { expect: { role: "alert" }, text: "changed on disk since the editor read it" },
      { expect: STATUS, text: "Unsaved changes" },
      { shot: "conflict" },
      { click: { role: "button", name: "Compare" } },
      { expect: { role: "dialog", name: "Compare api/Dockerfile" } },
      { expect: { role: "figure", name: "Change to Dockerfile" }, text: "Removed: HEALTHCHECK" },
      { expect: { role: "figure", name: "Change to Dockerfile" }, text: "Added: EXPOSE 3000 8080" },
      { shot: "compare" },
      { axe: { include: "[role=dialog]" } },
      { click: { role: "button", name: "Close", within: { role: "dialog", name: "Compare api/Dockerfile" } } },
      { click: { role: "button", name: "Overwrite" } },
      { expectIpc: { cmd: "craft_dockerfile_save", args: { path: PATH, overwrite: true, text: (t) => typeof t === "string" && t.includes("EXPOSE 3000 8080") } } },
      { expect: { role: "alert" }, count: 0 },
      { expect: { css: ".df-status-unsaved" }, count: 0 },
    ],
  },
  {
    id: "dockerfile-editor-reload",
    title: "Reload from disk after a conflict, and get the editor's text back with Undo",
    route: DOCKERFILE,
    scenario: "dockerfile-editor-changed",
    steps: [
      { expect: EDITOR },
      ...toLine("EXPOSE 3000"),
      { type: " 8080" },
      { press: "Control+s" },
      { click: { role: "button", name: "Reload From Disk" } },
      { expect: EDITOR, text: "HEALTHCHECK CMD curl" },
      { expect: { css: ".df-status-unsaved" }, count: 0 },
      { focus: EDITOR },
      { press: "Control+z" },
      { expect: EDITOR, text: "EXPOSE 3000 8080" },
      { expect: STATUS, text: "Unsaved changes" },
    ],
  },
  {
    id: "dockerfile-editor-changed",
    title: "Come back to the window after the file changed on disk, and reload it",
    route: DOCKERFILE,
    scenario: "dockerfile-editor-changed",
    steps: [
      { expect: EDITOR },
      { expect: STATUS, text: "1 problem, 7 warnings" },
      { run: ({ page }) => page.evaluate(() => window.dispatchEvent(new Event("focus"))), title: "Bring the window back" },
      { expect: { role: "status" }, text: "api/Dockerfile changed on disk" },
      { click: { role: "button", name: "Reload", exact: true } },
      { expect: EDITOR, text: "HEALTHCHECK CMD curl" },
      { expect: { css: ".df-status-unsaved" }, count: 0 },
    ],
  },
  {
    id: "dockerfile-editor-build",
    title: "Build… saves the editor's text first, then opens the build dialog",
    route: DOCKERFILE,
    steps: [
      { expect: EDITOR },
      ...toLine("EXPOSE 3000"),
      { type: " 8080" },
      { click: { role: "button", name: "Build…" } },
      { expectIpc: { cmd: "craft_dockerfile_save", args: { path: PATH, text: (t) => typeof t === "string" && t.includes("EXPOSE 3000 8080") } } },
      { expect: { role: "dialog", name: "Build an Image" } },
      { expect: { css: ".df-status-unsaved" }, count: 0 },
    ],
  },
  {
    id: "dockerfile-editor-kept",
    title: "Leave the editor with unsaved text and come back: the text and its undo history are still there",
    route: DOCKERFILE,
    steps: [
      { expect: EDITOR },
      ...toLine("EXPOSE 3000"),
      { type: " 8080" },
      { expect: STATUS, text: "Unsaved changes" },
      { go: "#/builds" },
      { expect: { role: "heading", name: "Builds", exact: true } },
      { go: DOCKERFILE },
      { expect: EDITOR, text: "EXPOSE 3000 8080" },
      { expect: STATUS, text: "Unsaved changes" },
      { focus: EDITOR },
      { press: "Control+z" },
      { expect: { css: ".df-status-unsaved" }, count: 0 },
    ],
  },
  {
    id: "dockerfile-editor-error",
    title: "Checking and saving fail when the folder goes away, and say so",
    route: DOCKERFILE,
    scenario: "dockerfile-editor-error",
    steps: [
      { expect: EDITOR },
      ...toLine("EXPOSE 3000"),
      { type: " 8080" },
      { expect: { role: "alert" }, text: "Couldn't check the editor's text" },
      { expect: STATUS, text: "Couldn't check the text" },
      { press: "Control+s" },
      { expect: { role: "alertdialog", name: "Couldn't save api/Dockerfile" } },
      { expect: STATUS, text: "Unsaved changes" },
    ],
  },
  {
    id: "dockerfile-editor-small-window",
    title: "At the smallest window the editor keeps at least 12 lines and the panel starts folded under it; a tab opens it and brings it into view",
    route: DOCKERFILE,
    viewport: { width: 960, height: 640 },
    steps: [
      { expect: EDITOR },
      { expect: PANEL, attr: { "data-panel": "folded" } },
      {
        title: "The editor shows 12 lines or more, and the page fits the window",
        run: async ({ page }) => {
          const seen = await room(page);
          if (seen.lines < 12) throw new Error(`The editor shows ${seen.lines.toFixed(1)} lines at 960x640; it should keep at least 12.`);
          if (seen.overflow > 1) throw new Error(`With the panel folded, the page scrolls ${seen.overflow} pixels past a 960x640 window.`);
        },
      },
      { shot: "small" },
      { click: { role: "tab", name: /^Optimize/ } },
      { expect: PANEL, attr: { "data-panel": "open" } },
      { expect: { role: "button", name: "Hide the Panel" } },
      {
        title: "The editor still shows 12 lines, and the opened panel is in view",
        run: async ({ page }) => {
          const seen = await room(page);
          if (seen.lines < 12) throw new Error(`The editor shows ${seen.lines.toFixed(1)} lines with the panel open at 960x640; it should keep at least 12.`);
          if (seen.panelBottom > seen.mainBottom + 1) throw new Error("The panel opened below the fold and stayed there.");
        },
      },
      { shot: "small-open" },
    ],
  },
  {
    id: "dockerfile-editor-panel",
    title: "Resize the panel under the editor with the keys and with a click, fold it with Enter and Ctrl+Shift+M, and find it as it was left after a reload",
    route: DOCKERFILE,
    viewport: { width: 1280, height: 800 },
    steps: [
      { expect: EDITOR },
      { expect: PANEL, attr: { "data-panel": "open" } },
      {
        title: "An 11-line file leaves its spare height to the panel, which opens at its tallest",
        run: async ({ page }) => {
          const bar = page.getByRole("separator", { name: "Panel height" });
          const [now, max] = [Number(await bar.getAttribute("aria-valuenow")), Number(await bar.getAttribute("aria-valuemax"))];
          if (now !== max) throw new Error(`The panel opened at ${now}% of the height, not the ${max}% an 11-line file leaves it.`);
        },
      },
      { expect: { role: "button", name: /^(Maximize|Restore) the Panel$/ }, count: 0 },
      { focus: SPLITTER },
      {
        title: "The arrow keys, End and Home move the bar, the editor keeps 12 lines, and a screen reader hears the panel's share",
        run: async ({ page }) => {
          const bar = page.getByRole("separator", { name: "Panel height" });
          const value = async (name) => Number(await bar.getAttribute(name));
          const height = () => page.locator(".df-panel").evaluate((el) => el.getBoundingClientRect().height);
          /** Waits up to a second for `ok` to hold, as the page paints each key press. */
          const until = async (ok, why) => {
            for (let i = 0; i < 20; i++, await page.waitForTimeout(50)) if (await ok()) return;
            throw new Error(why());
          };
          await page.keyboard.press("End");
          await until(async () => (await value("aria-valuenow")) === (await value("aria-valuemin")), () => "End didn't make the panel its shortest.");
          const [start, was] = [await value("aria-valuenow"), await height()];
          await page.keyboard.press("ArrowUp");
          await page.keyboard.press("ArrowUp");
          await until(async () => (await height()) - was >= 47, () => "Two presses of ArrowUp didn't make the panel 48 pixels taller.");
          await until(async () => (await value("aria-valuenow")) > start, () => "aria-valuenow didn't grow with the panel.");
          await page.keyboard.press("Home");
          await until(async () => (await value("aria-valuenow")) === (await value("aria-valuemax")), () => "Home didn't make the panel its tallest.");
          const seen = await room(page);
          if (seen.lines < 12) throw new Error(`At its tallest the panel leaves the editor ${seen.lines.toFixed(1)} lines; it should leave 12.`);
          if (seen.overflow > 1) throw new Error(`At its tallest the panel makes the page scroll ${seen.overflow} pixels.`);
          const text = await bar.getAttribute("aria-valuetext");
          if (!/^The panel takes \d+% of the height$/.test(text ?? "")) throw new Error(`The splitter reads "${text}" to a screen reader.`);
        },
      },
      { shot: "tallest" },
      { click: { role: "button", name: "Restore the Panel" } },
      { expect: { role: "button", name: "Maximize the Panel" } },
      { click: { role: "button", name: "Maximize the Panel" } },
      { expect: { role: "button", name: "Restore the Panel" } },
      { focus: SPLITTER },
      { press: "Enter" },
      { expect: PANEL, attr: { "data-panel": "folded" } },
      { expect: SPLITTER, count: 0 },
      { expect: { role: "button", name: "Show the Panel" }, state: "focused" },
      { shot: "folded" },
      { press: "Enter" },
      { expect: PANEL, attr: { "data-panel": "open" } },
      { expect: { role: "button", name: "Hide the Panel" }, state: "focused" },
      { click: { css: ".df-finding-row", hasText: "WORKDIR is a relative path" } },
      { press: "Control+Shift+M" },
      { expect: PANEL, attr: { "data-panel": "folded" } },
      { expect: EDITOR, state: "focused" },
      reload,
      { expect: EDITOR },
      { expect: PANEL, attr: { "data-panel": "folded" } },
      { click: { role: "tab", name: /^Security/ } },
      { expect: PANEL, attr: { "data-panel": "open" } },
      { expect: { role: "button", name: "Restore the Panel" } },
    ],
  },
  {
    id: "dockerfile-editor-card-follows",
    title: "A card open in the editor stays on its line when the stages strip appears above the editor and moves it down",
    route: DOCKERFILE,
    scenario: "dockerfile-editor-slow-check",
    viewport: { width: 1280, height: 800 },
    steps: [
      { expect: EDITOR },
      { expect: STATUS, text: "1 problem, 7 warnings" },
      { expect: { css: ".df-page .df-stages" }, count: 0 },
      { focus: EDITOR },
      { press: "Control+End" },
      { press: "Enter" },
      { type: "FROM node:22 AS build" },
      { press: "Control+Shift+Space" },
      { expect: { css: ".cm-df-help" }, text: "Starts a build stage" },
      {
        title: "Once the check adds the stages strip, FROM's card has moved down with its line",
        run: async ({ page }) => {
          const place = () =>
            page.evaluate(() => {
              const card = document.querySelector(".cm-df-help")?.closest(".cm-tooltip");
              const line = document.querySelector(".cm-activeLine");
              return card && line ? { card: card.getBoundingClientRect().top - line.getBoundingClientRect().top, editor: document.querySelector(".df-editor").getBoundingClientRect().top, strip: !!document.querySelector(".df-page .df-stages") } : null;
            });
          // A new card starts far off screen until CodeMirror measures it, so wait for it to sit by its line.
          let before = null;
          for (let i = 0, last = null; i < 60 && !before; i++, await page.waitForTimeout(50)) {
            const now = await place();
            if (now && last && Math.abs(now.card) < 600 && Math.abs(now.card - last.card) <= 0.5) before = now;
            last = now;
          }
          if (!before) throw new Error("FROM's card didn't settle beside its line.");
          if (before.strip) throw new Error("The stages strip was there before the card opened, so this flow can't tell whether the card follows the editor.");
          await page.locator(".df-page .df-stages").waitFor({ state: "visible", timeout: 10_000 });
          let after = await place();
          for (let i = 0; i < 60 && after && Math.abs(after.card - before.card) > 1; i++) {
            await page.waitForTimeout(50);
            after = await place();
          }
          if (!after) throw new Error("FROM's card closed when the stages strip appeared.");
          if (after.editor - before.editor < 20) throw new Error(`The stages strip moved the editor ${(after.editor - before.editor).toFixed(0)} px, too little for this flow to tell whether the card follows it.`);
          if (Math.abs(after.card - before.card) > 1) throw new Error(`The editor moved down ${(after.editor - before.editor).toFixed(0)} px and FROM's card stayed behind: it's ${(after.card - before.card).toFixed(0)} px from where it was against its line.`);
        },
      },
    ],
  },
  {
    id: "dockerfile-editor-long",
    title: "A 1,000-line Dockerfile: the editor is ready soon after its check, keystrokes on line 900 paint within budget, and a stage folds the others",
    route: LONG,
    timeout: 120_000,
    steps: [
      { expect: { role: "textbox", name: "monolith/Dockerfile" }, timeout: 20_000 },
      {
        title: "The editor is ready under 500 ms after the check arrives (2 seconds on a busy runner)",
        run: async ({ page }) => {
          const ms = await page.evaluate(() => {
            const check = performance.getEntriesByName("df-editor:check").at(-1);
            const ready = performance.getEntriesByName("df-editor:ready").at(-1);
            return check && ready ? ready.startTime - check.startTime : null;
          });
          if (ms == null) throw new Error("The editor didn't mark when the check arrived or when it was ready.");
          console.log(`    The editor was ready ${ms.toFixed(0)} ms after the check of the 1,000-line Dockerfile arrived.`);
          if (ms > 2000) throw new Error(`The editor took ${ms.toFixed(0)} ms to be ready after the check arrived; the budget is 500 ms.`);
        },
      },
      { focus: { role: "textbox", name: "monolith/Dockerfile" } },
      { press: "Control+g" },
      { type: "900" },
      { press: "Enter" },
      { press: "End" },
      { expect: STATUS, text: "Ln 900" },
      {
        title: "A keystroke on line 900 paints under 50 ms (200 ms on a busy runner)",
        run: async ({ page }) => {
          const ms = await keystrokes(page, 7);
          console.log(`    A keystroke on line 900 of 1,000 painted in ${ms.toFixed(1)} ms (median of 7).`);
          if (ms > 200) throw new Error(`A keystroke on line 900 took ${ms.toFixed(1)} ms to paint; the budget is 50 ms.`);
        },
      },
      { click: { role: "button", name: /^stage-3 from stage-2/ } },
      { expect: { role: "button", name: /^stage-3 from stage-2/ }, state: "pressed" },
      { expect: { css: ".cm-foldPlaceholder" }, count: { min: 10 } },
      { shot: "stage" },
      { click: { role: "button", name: /^stage-3 from stage-2/ } },
      { expect: { css: ".cm-foldPlaceholder" }, count: 0 },
    ],
  },
];

/** Audit routes for the editor's states, in every mode. */
export const a11y = [
  { id: "dockerfile-editor-help", route: DOCKERFILE, steps: [{ focus: ".cm-content" }, { press: "ArrowDown" }, { press: "Control+Shift+Space" }, { wait: 300 }] },
  // Enter selects the first match, so the audit sees the current match on the selection and the others.
  { id: "dockerfile-editor-search", route: DOCKERFILE, steps: [{ focus: ".cm-content" }, { press: "Control+f" }, { type: "npm" }, { press: "Enter" }, { wait: 300 }] },
  // Lines 2 to 4 hold an image tag, a problem's underline and an instruction's keyword, selected.
  { id: "dockerfile-editor-selection", route: DOCKERFILE, steps: [{ focus: ".cm-content" }, { press: "Control+Home" }, { press: "ArrowDown" }, { press: "Shift+ArrowDown" }, { press: "Shift+ArrowDown" }, { press: "Shift+End" }, { wait: 300 }] },
  { id: "dockerfile-editor-unsaved", route: DOCKERFILE, steps: [{ focus: ".cm-content" }, { press: "End" }, { type: " " }, { wait: 600 }] },
  { id: "dockerfile-editor-conflict", route: `?scenario=dockerfile-editor-changed${DOCKERFILE}`, steps: [{ focus: ".cm-content" }, { press: "End" }, { type: " " }, { press: "Control+s" }, { wait: 600 }] },
  { id: "dockerfile-editor-compare", route: `?scenario=dockerfile-editor-changed${DOCKERFILE}`, steps: [{ focus: ".cm-content" }, { press: "End" }, { type: " " }, { press: "Control+s" }, { wait: 600 }, { click: { role: "button", name: "Compare" } }, { wait: 400 }] },
  { id: "dockerfile-editor-long", route: LONG },
  // Two stages, and lines wider than the editor at every window size, so the code scrolls sideways.
  { id: "dockerfile-editor-wide", route: WIDE },
  // The panel folded to its tabs, and the bar between it and the editor focused.
  { id: "dockerfile-editor-folded", route: `${DOCKERFILE}&tab=findings`, steps: [{ click: { role: "button", name: "Hide the Panel" } }, { wait: 300 }] },
  { id: "dockerfile-editor-splitter", route: `${DOCKERFILE}&tab=findings`, steps: [{ focus: ".df-splitter" }, { wait: 200 }] },
  // An insight opened in its row, on the row's tint.
  { id: "dockerfile-editor-insight-open", route: `${DOCKERFILE}&tab=optimize`, steps: [{ click: ".dfi-row-toggle:has-text('Any code change reinstalls')" }, { wait: 500 }] },
];
