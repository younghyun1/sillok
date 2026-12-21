import { expect, type Page } from "@playwright/test";

/** Check what the service worker actually stored, including worker-only WASM and lazy views. */
export async function inspectBundle(page: Page): Promise<void> {
  const result = await page.evaluate(async () => {
    await navigator.serviceWorker.ready;
    const versions = (await caches.keys()).filter(key => key.startsWith("sillok-static-"));
    if (versions.length !== 1 || !versions[0]) throw new Error("Expected one installed cache");
    const cache = await caches.open(versions[0]);
    const keys = await cache.keys();
    const files = await Promise.all(keys.map(async key => {
      const response = await cache.match(key);
      if (!response) throw new Error("Missing offline asset");
      return {
        path: new URL(key.url).pathname,
        bytes: Number(response.headers.get("content-length")),
        encoding: response.headers.get("content-encoding"),
        type: response.headers.get("content-type"),
        vary: response.headers.get("vary"),
        cache: response.headers.get("cache-control"),
      };
    }));
    const wasm = files.filter(file => file.path.endsWith(".wasm"));
    return {
      wasm, bytes: files.reduce((sum, file) => sum + file.bytes, 0),
      unknown: files.some(file => file.bytes <= 0),
      unexpected: files.filter(file => /\.(?:br|gz)$|^\/(?:v2|signin)\//.test(file.path)),
    };
  });
  expect(result.unexpected).toEqual([]);
  expect(result.wasm).toHaveLength(1);
  expect(result.unknown).toBe(false);
  // Count the entire installed set, including lazy views, at the negotiated wire size.
  expect(result.bytes).toBeLessThanOrEqual(3 * 1024 * 1024);
  for (const module of result.wasm) {
    expect(module.encoding).toMatch(/^(br|gzip)$/);
    expect(module.type).toBe("application/wasm");
    expect(module.vary?.toLowerCase()).toContain("accept-encoding");
    expect(module.cache).toContain("immutable");
  }
  console.log(JSON.stringify({ offlineBundle: result.bytes, wasm: result.wasm, lengthUnavailable: result.unknown }));
  // An installed worker must let a release link fetch the current shell. The next reload is offline.
  const fresh = await page.goto("/?update=latest");
  expect(fresh?.status()).toBe(200);
  expect(fresh?.fromServiceWorker()).toBe(false);
  await expect(page.getByLabel("Local password", { exact: true })).toBeVisible();
  expect(new URL(page.url()).search).toBe("");
}

/** Measure a complete offline reload through the first actionable item, including form entry. */
export async function reopen(page: Page, secret: string, marker: string): Promise<void> {
  await page.reload();
  await page.getByLabel("Local password", { exact: true }).fill(secret);
  await page.getByLabel("Keep unlocked on this browser").selectOption("0");
  const unlock = page.getByRole("button", { name: "Unlock", exact: true });
  await unlock.evaluate(element => element.addEventListener("click", () => performance.mark("unlock"), { once: true }));
  await unlock.click();
  await page.getByRole("button", { name: "Complete " + marker, exact: true }).click({ trial: true });
  const timing = await page.evaluate(() => ({
    reloadMs: Math.round(performance.now()),
    unlockMs: Math.round(performance.measure("unlocked", "unlock").duration),
  }));
  console.log(JSON.stringify({ offlineTiming: timing }));
}
