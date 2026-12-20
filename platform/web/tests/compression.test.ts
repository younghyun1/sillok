import { strict as assert } from "node:assert";
import { test } from "node:test";
import { brotliDecompressSync, gunzipSync } from "node:zlib";
import { variants } from "../compression.ts";

test("compressed representations round trip binary and UTF-8 assets exactly", () => {
  for (const [path, contents] of [
    ["assets/core-q.wasm", new Uint8Array(8192).fill(254)],
    ["assets/app-x.js", "오늘 · ".repeat(1024)],
  ] as const) {
    const output = variants(path, contents);
    assert.deepEqual(output.map(([key]) => key), [path + ".br", path + ".gz"]);
    for (const [name, data] of output)
      assert.deepEqual(name.endsWith(".gz") ? gunzipSync(data) : brotliDecompressSync(data), Buffer.from(contents));
  }
});

test("precompression excludes tiny files, documents, maps, service worker and generated variants", () => {
  const large = "a".repeat(4096);
  for (const path of ["service.js", "index.html", "assets/json.js.map", "assets/main.js.gz", "assets/sub/file.js"])
    assert.deepEqual(variants(path, large), []);
  assert.deepEqual(variants("assets/empty.css", ".a{}"), []);
});
