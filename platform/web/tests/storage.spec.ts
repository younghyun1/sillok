import { expect, test } from "@playwright/test";
import { readFile } from "node:fs/promises";
import { stripTypeScriptTypes } from "node:module";

/** Exercise the production IndexedDB implementation with a failure in a later batch. */
test("an interrupted checkpoint leaves all earlier blocks and the previous root intact", async ({ page, baseURL }) => {
  test.skip(process.env["SILLOK_EXAMPLE"] === "1");
  if (!baseURL) throw new Error("No lab origin");
  for (const name of ["database", "files"]) {
    const body = stripTypeScriptTypes(await readFile("src/worker/" + name + ".ts", "utf-8"));
    await page.route(baseURL + "/worker/" + name + ".ts", route => route.fulfill({ contentType: "text/javascript", body }));
  }
  await page.route(baseURL + "/transaction", route => route.fulfill({ contentType: "text/html", body: "<title>Storage fixture</title>" }));
  await page.goto("/transaction");
  const result = await page.evaluate(async path => {
    const disk = await import(path) as typeof import("../src/worker/database.ts");
    const db = await disk.connect();
    const blocks = Array.from({ length: 99 }, (_, slot) => slot);
    const revision = crypto.randomUUID();
    const update = { base: revision, root: { revision: crypto.randomUUID() }, total: blocks.length, blocks };
    await disk.publish(db, { ...update, base: null, root: { revision } }, n => "old " + n);
    let stopped = false;
    let processed = 0;
    try {
      await disk.publish(db, update, n => {
        processed++;
        if (n === 88) throw new Error("simulated seal failure");
        return "new " + n;
      });
    } catch { stopped = true; }
    const original = await disk.metadata(db);
    let same = 0;
    for await (const [slot, data] of disk.blocks(db, blocks.length)) if (data === "old " + slot) same++;
    await disk.publish(db, update, n => "new " + n);
    let stale = false;
    try { await disk.publish(db, update, () => "must not be stored"); } catch { stale = true; }
    let replaced = 0;
    for await (const [slot, data] of disk.blocks(db, blocks.length)) if (data === "new " + slot) replaced++;
    const latest = await disk.metadata(db);
    db.close();
    return { stopped, processed, stale, same, replaced, original: original?.revision === revision, latest: latest?.revision === update.root.revision };
  }, "/worker/database.ts");
  expect(result).toEqual({ stopped: true, processed: 89, stale: true, same: 99, replaced: 99, original: true, latest: true });
});
