// Links from the docs into Quayside. A chain of bold UI names in a docs page, such as
// **Extensions** > **Marketplace**, becomes a quayside://open link when the whole chain is a key
// here, so a reader with Quayside installed can jump straight to that page. Chains that aren't
// listed, like Windows' own **Settings** > **Apps**, stay plain text.
//
// The app opens only top-level pages with at most one tab, section or registry
// (src/lib/links.ts and src-tauri/src/links.rs); app-links.test.mjs checks every route here.

/** The chain as written (names joined by " > ") to the app route it opens. */
export const APP_LINKS = {
  "Extensions > Installed": "/extensions?tab=installed",
  "Extensions > Marketplace": "/extensions?tab=marketplace",
  "Settings > About": "/settings?section=about",
  "Settings > Registries": "/settings?section=registries",
  "Settings > Images": "/settings?section=images",
  "Settings > Updates": "/settings?section=updates",
  "Settings > Appearance": "/settings?section=appearance",
  "Settings > Appearance > Text size": "/settings?section=appearance",
  "Settings > Engines": "/settings?section=engines",
  "Settings > Engines > GPUs": "/settings?section=engines",
  "Settings > Engine resources": "/settings?section=resources",
  "Settings > Engines > Move…": "/move",
  "Engines > Find on every engine": "/engines",
  "Settings > Remote engines": "/settings?section=remote-engines",
  "Settings > WSL distros": "/settings?section=wsl-distros",
  "Settings > WSL memory": "/settings?section=wsl-memory",
  "Settings > Docker API": "/settings?section=docker-api",
  "Settings > Docker API > Get the docker CLI": "/settings?section=docker-api",
  "Settings > Command line": "/settings?section=command-line",
  "Settings > Network": "/settings?section=network",
  "Settings > Network > Test": "/settings?section=network",
  "Diagnostics > Calls": "/diagnostics?tab=calls",
  "Diagnostics > Network Doctor": "/diagnostics?tab=network",
  "Settings > Kubernetes": "/settings?section=kubernetes",
  "Settings > Kubernetes > Remove…": "/settings?section=kubernetes",
  "Settings > Dev containers": "/settings?section=dev-containers",
  "Settings > Startup": "/settings?section=startup",
  "Settings > Notifications": "/settings?section=notifications",
  "Settings > Logs": "/settings?section=logs",
  "Settings > Keyboard": "/settings?section=keyboard",
  "Settings > Backup": "/settings?section=backup",
  "Settings > Labs": "/settings?section=labs",
  "Settings > Organization": "/settings?section=organization",
  "Settings > Local domains": "/settings?section=local-domains",
  "Settings > Alert rules": "/settings?section=log-alerts",
  "Settings > Resource saver": "/settings?section=resource-saver",
  "Settings > Test sessions": "/settings?section=tests",
  "Settings > Linux machines": "/settings?section=machines",
  "Settings > Windows containers": "/settings?section=windows-containers",
  "Settings > About > View Policy": "/settings?section=about",
  "Storage > Where data lives": "/storage",
  "Storage > WSL disks": "/storage",
  "Storage > WSL memory": "/storage",
  "Ports > Reserved by Windows": "/ports",
  "Devices > Shared, not plugged in": "/devices",
  "Pods > Secrets": "/pods?tab=secrets",
  "Pods > systemd Units": "/pods?tab=units",
  "Sandboxes > New Sandbox": "/sandboxes",
  "AI > MCP servers": "/ai?section=mcp-servers",
};

const CHAIN = /<strong>[^<]+<\/strong>(?:\s*&gt;\s*<strong>[^<]+<\/strong>)+/g;
// Headings, links and code keep their chains as they are.
const SKIP = /(<h[1-6][\s>][\s\S]*?<\/h[1-6]>|<a\s[\s\S]*?<\/a>|<code[\s>][\s\S]*?<\/code>|<pre[\s>][\s\S]*?<\/pre>)/;

const names = (html) => html.split(/\s*&gt;\s*/).map((s) => s.replace(/<\/?strong>/g, "").replace(/&amp;/g, "&").trim());

/** Rendered docs HTML with each listed chain wrapped in a link that opens Quayside on that page. */
export function linkAppChains(html) {
  return html
    .split(SKIP)
    .map((part, i) =>
      i % 2
        ? part
        : part.replace(CHAIN, (chain) => {
            const label = names(chain).join(" > ");
            const route = APP_LINKS[label];
            if (!route) return chain;
            return `<a class="app-link" href="quayside://open${route}" aria-label="${label.replace(/&/g, "&amp;").replace(/>/g, "&gt;")}, opens in Quayside" title="Open in Quayside">${chain}</a>`;
          }),
    )
    .join("");
}
