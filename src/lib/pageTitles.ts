import type { Translate } from "./i18n";

/**
 * The window's title for every route (WCAG 2.4.2), read in the window's language. The first
 * pattern that matches wins, so a detail page sits above its list. `src/test/titles.test.ts` walks
 * the routes in `src/App.tsx` and fails on any that would be titled "Quayside" alone. It loads after
 * first paint; until then the window keeps index.html's "Quayside".
 */
const PAGES: [RegExp, (t: Translate) => string][] = [
  [/^\/containers\/.+/, (t) => t("titles.container", "Container")],
  [/^\/containers/, (t) => t("nav.containers", "Containers")],
  [/^\/images\/compare/, (t) => t("compare.compareImages", "Compare Images")],
  [/^\/images\/.+/, (t) => t("titles.image", "Image")],
  [/^\/images/, (t) => t("nav.images", "Images")],
  [/^\/apps\/devcontainer\/.+/, (t) => t("titles.devContainer", "Dev Container")],
  [/^\/apps\/k8s\/.+/, (t) => t("titles.kubeApp", "Kubernetes App")],
  [/^\/apps\/[^/]+\/kubernetes$/, (t) => t("titles.composeToKube", "Preview for Kubernetes")],
  [/^\/apps\/.+/, (t) => t("titles.app", "App")],
  [/^\/apps/, (t) => t("nav.apps", "Apps")],
  [/^\/builds\/dockerfile/, (t) => t("titles.dockerfile", "Dockerfile")],
  [/^\/builds\/containerize/, (t) => t("titles.containerize", "Containerize")],
  [/^\/builds\/bake/, (t) => t("titles.bake", "Bake")],
  [/^\/builds\/.+/, (t) => t("titles.build", "Build")],
  [/^\/builds/, (t) => t("nav.builds", "Builds")],
  [/^\/kubernetes/, (t) => t("nav.kubernetes", "Kubernetes")],
  [/^\/deploy/, (t) => t("nav.deploy", "Deploy")],
  [/^\/explore\/repo/, (t) => t("titles.repository", "Repository")],
  [/^\/explore\/files/, (t) => t("titles.imageFiles", "Image Files")],
  [/^\/explore\/manifest/, (t) => t("titles.manifest", "Manifest")],
  [/^\/explore/, (t) => t("nav.explore", "Explore")],
  [/^\/volumes\/.+/, (t) => t("titles.volume", "Volume")],
  [/^\/volumes/, (t) => t("nav.volumes", "Volumes")],
  [/^\/networks\/.+/, (t) => t("titles.network", "Network")],
  [/^\/networks/, (t) => t("nav.networks", "Networks")],
  [/^\/ports/, (t) => t("nav.ports", "Ports")],
  [/^\/devices/, (t) => t("nav.devices", "Devices")],
  [/^\/pods\/.+/, (t) => t("titles.pod", "Pod")],
  [/^\/pods/, (t) => t("nav.pods", "Pods")],
  [/^\/machines\/.+/, (t) => t("titles.machine", "Machine")],
  [/^\/machines/, (t) => t("nav.machines", "Machines")],
  [/^\/storage/, (t) => t("nav.storage", "Storage")],
  [/^\/sandboxes\/.+/, (t) => t("titles.sandbox", "Sandbox")],
  [/^\/sandboxes/, (t) => t("nav.sandboxes", "Sandboxes")],
  [/^\/templates/, (t) => t("nav.templates", "Templates")],
  [/^\/models/, (t) => t("nav.models", "Models")],
  [/^\/tests\/.+/, (t) => t("titles.testSession", "Test Session")],
  [/^\/tests/, (t) => t("nav.tests", "Tests")],
  [/^\/(?:extensions\/.+|ext\/)/, (t) => t("titles.extension", "Extension")],
  [/^\/extensions/, (t) => t("nav.extensions", "Extensions")],
  [/^\/move/, (t) => t("titles.move", "Move to Another Engine")],
  [/^\/engines/, (t) => t("nav.engines", "Engines")],
  [/^\/windows-containers/, (t) => t("windowsContainers.page.title", "Windows containers")],
  [/^\/ai\/mcp\/.+/, (t) => t("titles.mcpServer", "MCP Server")],
  [/^\/ai/, (t) => t("nav.ai.label", "AI")],
  [/^\/security/, (t) => t("nav.security", "Security")],
  [/^\/settings/, (t) => t("nav.settings", "Settings")],
  [/^\/diagnostics/, (t) => t("nav.diagnostics", "Diagnostics")],
  [/^\/compatibility/, (t) => t("titles.compatibility", "Engine Compatibility")],
];

/** A route's own title, such as "Containers" or "Container", or null for a path no page has. */
export function pageTitle(pathname: string, t: Translate): string | null {
  return PAGES.find(([pattern]) => pattern.test(pathname))?.[1](t) ?? null;
}

/**
 * The whole window title: the object a detail page shows first, then the page, then the app, as
 * "shop-api-1 · Container · Quayside".
 */
export function windowTitle(pathname: string, subject: string | null, t: Translate): string {
  // A list page has no object of its own, even while the page you just left is still on its way out.
  const detail = pathname.split("/").filter(Boolean).length > 1;
  // i18n-ignore: the product's name and a separator
  return [detail ? subject : null, pageTitle(pathname, t), "Quayside"].filter(Boolean).join(" · ");
}
