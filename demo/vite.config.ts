// The demo build: the real UI over mocked IPC, for docs screenshots. `npm run demo:dev` / `demo:build`.
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import { fileURLToPath } from "node:url";

const here = fileURLToPath(new URL(".", import.meta.url));
const repo = fileURLToPath(new URL("..", import.meta.url));

export default defineConfig({
  root: here,
  plugins: [react()],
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
  },
});
