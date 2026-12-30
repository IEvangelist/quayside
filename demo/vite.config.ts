// The demo build: the real UI over mocked IPC, for docs screenshots. `pnpm demo:dev` / `demo:build`.
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import optimizeLocales from "@react-aria/optimize-locales-plugin";
import { fileURLToPath } from "node:url";
import { quaysideI18n } from "../scripts/vite-i18n.mjs";

const here = fileURLToPath(new URL(".", import.meta.url));
const repo = fileURLToPath(new URL("..", import.meta.url));

export default defineConfig({
  root: here,
  // React Aria's languages as the app builds them (vite.config.ts), so the demo switches languages the same way.
  plugins: [quaysideI18n(), { ...optimizeLocales.vite({ locales: ["en-US"] }), enforce: "pre" as const }, react()],
  publicDir: `${repo}public`,
  clearScreen: false,
  server: {
    port: 1430,
    strictPort: true,
    fs: { allow: [repo] },
  },
  build: {
    outDir: `${repo}dist-demo`,
    emptyOutDir: true,
    chunkSizeWarningLimit: 4096,
    // As the app builds (vite.config.ts): pages fetch their shared chunks as they load.
    modulePreload: false,
  },
});
