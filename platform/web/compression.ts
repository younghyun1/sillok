import { brotliCompressSync, constants, gzipSync } from "node:zlib";
import type { Plugin } from "vite";

// Keep the canonical name in HTML and the offline manifest. The relay selects
// the on-disk representation without compressing authenticated responses.
export function variants(path: string, source: string | Uint8Array): [string, Uint8Array][] {
  if (!/^assets\/[^/]+\.(?:wasm|js|css)$/.test(path)) return [];
  const raw = typeof source === "string" ? Buffer.from(source) : source;
  if (raw.byteLength < 1024) return [];
  const br = brotliCompressSync(raw, { params: {
    [constants.BROTLI_PARAM_QUALITY]: 10,
    [constants.BROTLI_PARAM_SIZE_HINT]: raw.byteLength,
    [constants.BROTLI_PARAM_MODE]: path.endsWith(".wasm") ? constants.BROTLI_MODE_GENERIC : constants.BROTLI_MODE_TEXT,
  } });
  const gz = gzipSync(raw, { level: 9 });
  const files: [string, Uint8Array][] = [];
  if (br.byteLength < raw.byteLength) files.push([path + ".br", br]);
  if (gz.byteLength < raw.byteLength) files.push([path + ".gz", gz]);
  return files;
}

export function compression(): Plugin {
  return {
    name: "sillok-precompress",
    apply: "build",
    enforce: "post",
    generateBundle: {
      order: "post",
      handler(_options, bundle) {
        for (const item of Object.values(bundle)) {
          const data = item.type === "chunk" ? item.code : item.source;
          for (const [fileName, source] of variants(item.fileName, data))
            this.emitFile({ type: "asset", fileName, source });
        }
      },
    },
  };
}
