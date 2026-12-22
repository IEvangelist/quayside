import { StrictMode } from "react";
import { createRoot, hydrateRoot } from "react-dom/client";
import { BrowserRouter } from "react-router";
import { App } from "./App";
import { loadPost } from "./blog";
import { loadDoc } from "./content";
import "./styles/site.css";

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
