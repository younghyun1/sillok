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
          ...Object.keys(bundle).filter(path => path.startsWith("assets/")).sort().map(path => "/" + path)];
        const digest = createHash("sha256").update(JSON.stringify(files)).update(script.code).digest("hex");
        const code = script.code.replace(/["']SILLOK_ASSET_VERSION["']/, JSON.stringify(digest))
          .replace(/["']SILLOK_STATIC_FILES["']/, () => JSON.stringify(JSON.stringify(files)));
        if (code === script.code || code.includes("SILLOK_")) this.error("Service worker manifest was not injected");
        script.code = code;
      },
    },
  };
}

export default defineConfig(({ mode }) => ({
  plugins: [solid(), ...(mode === "demo" ? [] : [inventory()])],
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
