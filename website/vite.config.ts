import react from "@vitejs/plugin-react";
import { fileURLToPath } from "node:url";
import { defineConfig } from "vite";
import { markdown } from "./scripts/markdown.mjs";

const site = fileURLToPath(new URL(".", import.meta.url));
const repo = fileURLToPath(new URL("..", import.meta.url));

export const base = "/quayside/";

export default defineConfig({
  root: site,
  base,
  publicDir: "public",
  plugins: [markdown({ base }), react()],
  resolve: {
    alias: {
      "@app": `${repo}src`,
      "@site": `${site}src`,
    },
  },
  server: {
    port: 4321,
    strictPort: true,
    fs: { allow: [repo] },
  },
  preview: {
    port: 4322,
    strictPort: true,
  },
  build: {
    outDir: "dist",
    emptyOutDir: true,
  },
});
