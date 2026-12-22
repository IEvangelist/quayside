import { StrictMode } from "react";
import { createRoot, hydrateRoot } from "react-dom/client";
import { BrowserRouter } from "react-router";
import { App } from "./App";
import { loadPost } from "./blog";
import { loadDoc } from "./content";
import "./styles/site.css";

// A deploy replaces every chunk, so a page loaded before it can ask for one that's gone. Reload
// once to pick up the new build; the timestamp stops a loop if the reload hits the same error.
window.addEventListener("vite:preloadError", (event) => {
  const last = Number(sessionStorage.getItem("quayside:reloaded") ?? 0);
  if (Date.now() - last < 10_000) return;
  sessionStorage.setItem("quayside:reloaded", String(Date.now()));
  event.preventDefault();
  location.reload();
});

const basename = import.meta.env.BASE_URL.replace(/\/$/, "");
// GitHub Pages answers /docs/install/ with 404.html, which wouldn't hydrate; drop the slash first.
const trailing = location.pathname.length > basename.length + 1 && location.pathname.endsWith("/");
if (trailing) location.replace(`${location.pathname.replace(/\/+$/, "")}${location.search}${location.hash}`);
const root = document.getElementById("root")!;
const tree = (
  <StrictMode>
    <BrowserRouter basename={basename}>
      <App />
    </BrowserRouter>
  </StrictMode>
);

// Prerendered pages hydrate once their Markdown is loaded, so the first render matches the HTML.
const match = /\/docs(?:\/([^/?#]+))?\/?$/.exec(location.pathname.slice(basename.length));
const slug = match ? (match[1] ?? "introduction") : null;
const post = /^\/blog\/([^/?#]+)\/?$/.exec(location.pathname.slice(basename.length))?.[1];
if (!trailing) {
  await (slug ? loadDoc(slug) : post ? loadPost(post)?.catch(() => null) : null);
  if (root.firstElementChild) hydrateRoot(root, tree);
  else createRoot(root).render(tree);
}
