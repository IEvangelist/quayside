// The final docs pass (docs/specs/w5-docs-polish.md). A quayside://open link from the docs site
// (website/src/app-links.mjs) reaches a running window as a quayside://link event, and the window
// then takes the page from link_take. A flow hands the demo that page as window.__quaysideDocsLink
// and sends the event (e2e/flows/w5-docs-polish.mjs); the page is taken once, as the backend's is.
import type { Handler } from "../plumbing";

declare global {
  interface Window {
    __quaysideDocsLink?: string | null;
  }
}

export const scenarios: Record<string, string> = {};

export const wraps: Record<string, (base: Handler) => Handler> = {
  link_take: (base) => (args) => {
    const route = window.__quaysideDocsLink;
    if (route == null) return base(args);
    window.__quaysideDocsLink = null;
    return route;
  },
};
