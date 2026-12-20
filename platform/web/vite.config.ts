import { readFileSync } from "node:fs";
import { compression } from "./compression.ts";
import { createHash } from "node:crypto";
import { defineConfig, type Plugin } from "vite";
import solid from "@solidjs/vite-plugin";

// Cache an explicit list of first-party static files. No automatic runtime caching.
function inventory(): Plugin {
  return {
    name: "sillok-offline-assets",
    enforce: "post",
    generateBundle: {
      order: "post",
      handler(_options, bundle) {
        const script = bundle["service.js"];
        if (!script || script.type !== "chunk") this.error("Missing service worker");
        const files = ["/", "/sillok.webmanifest",
          ...[32, 64, 192, 512].map(n => "/brand/sillok-" + n + ".png"),
          ...Object.keys(bundle).filter(path => path.startsWith("assets/") && !/\.(?:br|gz)$/.test(path)).sort().map(path => "/" + path)];
        // Non-hashed paths can change without changing the JS or WASM entry points.
        const index = bundle["index.html"];
        if (!index || index.type !== "asset") this.error("Missing index");
        const hash = createHash("sha256").update(JSON.stringify(files)).update(script.code).update(index.source);
        for (const path of files) {
          if (path !== "/" && !path.startsWith("/assets/"))
            hash.update(readFileSync(new URL("./public" + path, import.meta.url)));
        }
        const digest = hash.digest("hex");
        // Rolldown can fold the version into its prefix and choose any JavaScript string delimiter.
        if (!script.code.includes("SILLOK_ASSET_VERSION") || !script.code.includes("SILLOK_STATIC_FILES"))
          this.error("Missing service worker manifest markers");
        const list = JSON.stringify(JSON.stringify(files));
        const code = script.code.replaceAll("SILLOK_ASSET_VERSION", digest)
          .replace(/["'`]SILLOK_STATIC_FILES["'`]/g, () => list);
        if (code.includes("SILLOK_STATIC_FILES")) this.error("Service worker manifest was not injected");
        script.code = code;
      },
    },
  };
}

export default defineConfig(({ mode }) => ({
  plugins: [solid(), ...(mode === "demo" ? [] : [inventory()]), compression()],
  worker: { format: "es" },
  build: {
    outDir: mode === "demo" ? "demo" : "dist",
    target: "es2023",
    assetsInlineLimit: 0,
    sourcemap: false,
    rolldownOptions: {
      input: mode === "demo" ? ["index.html", "canvas.html"] : { main: "index.html", service: "src/service.ts" },
      output: { entryFileNames: chunk => chunk.name === "service" ? "service.js" : "assets/[name]-[hash].js" },
    },
  },
}));
