import { compression } from "./compression.ts";
import { defineConfig } from "vite";
import solid from "@solidjs/vite-plugin";

// Account pages must also ship when there is no web vault, WASM or service worker.
export default defineConfig({
  root: "signin",
  base: "/signin/",
  publicDir: false,
  plugins: [solid(), compression()],
  build: {
    outDir: "../dist/signin",
    emptyOutDir: true,
    assetsInlineLimit: 0,
    sourcemap: false,
    target: "es2023",
  },
});
