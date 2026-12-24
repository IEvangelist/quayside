// Shared by diagram-shots.mjs and diagram-a11y.mjs: the docs pages that place a diagram, and a
// browser to open them in.
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const docs = join(dirname(fileURLToPath(import.meta.url)), "..", "website", "content", "docs");

export const diagramPages = () =>
  readdirSync(docs)
    .filter((f) => f.endsWith(".md") && /^::diagram\s/m.test(readFileSync(join(docs, f), "utf8")))
    .map((f) => f.replace(/\.md$/, ""));

/** Chrome, or Edge on Windows machines without it; CHROME_PATH picks another. */
export async function launch(chromium) {
  if (process.env.CHROME_PATH) return chromium.launch({ executablePath: process.env.CHROME_PATH, headless: true });
  try {
    return await chromium.launch({ channel: "chrome", headless: true });
  } catch (error) {
    return chromium.launch({ channel: "msedge", headless: true }).catch(() => Promise.reject(error));
  }
}
