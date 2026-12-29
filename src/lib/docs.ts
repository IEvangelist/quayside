/** The docs site, and which page covers each part of the app. */
export const DOCS_URL = "https://ievangelist.github.io/quayside/docs/";

// Most specific first: the first prefix the path starts with wins.
const pages: [prefix: string, page: string][] = [
  ["/containers/", "container-details"],
  ["/containers", "containers"],
  ["/images/", "image-details"],
  ["/images", "images"],
  ["/apps/k8s/", "kubernetes"],
  ["/apps/", "app-details"],
  ["/apps", "apps"],
  ["/move", "engines#move-to-another-engine"],
  ["/engines", "engines#every-engine-at-once"],
  ["/windows-containers", "engines#windows-containers"],
  ["/deploy", "deploy"],
  ["/ai", "ai"],
  ["/explore", "explore"],
  ["/builds", "builds"],
  ["/volumes", "volumes"],
  ["/networks", "networks"],
  ["/storage", "storage"],
  ["/security", "security"],
  ["/kubernetes", "kubernetes#the-cluster-browser"],
  ["/extensions", "extensions"],
  ["/tests", "testcontainers"],
  ["/ext/", "extension-api"],
  ["/settings", "settings"],
  ["/diagnostics", "diagnostics"],
  ["/compatibility", "compatibility"],
];

/** The docs page for an app route, or the introduction when no page covers it. */
export function docsUrl(path: string) {
  const page = pages.find(([prefix]) => path.startsWith(prefix))?.[1] ?? "introduction";
  return `${DOCS_URL}${page}`;
}
