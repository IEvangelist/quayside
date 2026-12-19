import { StrictMode } from "react";
import { createRoot, hydrateRoot } from "react-dom/client";
import { BrowserRouter } from "react-router";
import { App } from "./App";
import { loadDoc } from "./content";
import "./styles/site.css";

const basename = import.meta.env.BASE_URL.replace(/\/$/, "");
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
await (slug ? loadDoc(slug) : null);

if (root.firstElementChild) hydrateRoot(root, tree);
else createRoot(root).render(tree);
