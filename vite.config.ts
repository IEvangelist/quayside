/// <reference types="vitest/config" />
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import optimizeLocales from "@react-aria/optimize-locales-plugin";
// @ts-expect-error type error without @types/node package
import process from "node:process";
import { quaysideI18n } from "./scripts/vite-i18n.mjs";
const host = process.env.TAURI_DEV_HOST;

// https://vite.dev/config/
export default defineConfig(() => ({
  // React Aria's strings for the Preview languages load as chunks when one is picked (scripts/vite-i18n.mjs);
  // its strings for its other 27 languages never show, so they stay out.
  // Manual vendor chunks were tried and made startup larger: Rolldown then splits shared code into
  // 70-odd preloaded files instead of keeping it in the entry (docs/performance.md).
  plugins: [quaysideI18n(), { ...optimizeLocales.vite({ locales: ["en-US"] }), enforce: "pre" as const }, react()],

  build: {
    // No list of each lazy chunk's dependencies in the entry: that list cost 16 KB of startup, mostly
    // App.tsx's pages. A page fetches its shared chunks when it loads, from disk, and App warms every
    // page once Quayside is idle (docs/performance.md).
    modulePreload: false,
  },

  // On a PC that's busy building, DOM tests take several times as long as they do on CI, so vitest's
  // 5 s default failed tests that were only slow. One that hangs still fails.
  test: {
    testTimeout: 20_000,
  },

  // Vite options tailored for Tauri development and only applied in `tauri dev` or `tauri build`
  //
  // 1. prevent Vite from obscuring rust errors
  clearScreen: false,
  // 2. tauri expects a fixed port, fail if that port is not available
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host
      ? {
          protocol: "ws",
          host,
          port: 1421,
        }
      : undefined,
    watch: {
      // 3. tell Vite to ignore watching `src-tauri`
      ignored: ["**/src-tauri/**"],
    },
  },
}));
