import { expect, test, type Page } from "@playwright/test";
import { readFile } from "node:fs/promises";
import { hour } from "../src/lifetime.ts";

const password = "Disposable trusted browser test passphrase";
const title = "Schedule a pickup";
const button = (page: Page, name: string) => page.getByRole("button", { name, exact: true });
const field = (page: Page) => page.getByLabel("Local password", { exact: true });
const duration = (page: Page) => page.getByLabel("Keep unlocked on this browser");
const work = (page: Page) => page.getByText(title, { exact: true }).first();
const shots = process.env["SILLOK_NAVIGATION_SCREENSHOTS"];

test.beforeEach(async ({ page }) => {
  test.skip(process.env["SILLOK_EXAMPLE"] === "1");
  await page.goto("/");
  await page.getByLabel("New local password").fill(password);
  await page.getByLabel("Confirm password").fill(password);
  const kit = page.getByLabel("New recovery kit");
  await expect(kit).toHaveText(/^[A-Z2-7]{52}$/);
  await page.getByLabel("Final eight characters").fill((await kit.innerText()).slice(-8));
  await button(page, "Create vault").click();
  await button(page, "Add task").click();
  await page.getByLabel("Title", { exact: true }).fill(title);
  await page.keyboard.press("Control+Enter");
  await expect(work(page)).toBeVisible();
  await page.reload();
  await expect(field(page)).toBeVisible();
});

async function unlock(page: Page, hours = "24"): Promise<void> {
  await field(page).fill(password);
  await duration(page).selectOption(hours);
  await button(page, "Unlock").click();
  await expect(work(page)).toBeVisible();
}

/** Only metadata leaves the test browser. Never export the CryptoKey. */
async function record(page: Page, tamper = false) {
  return page.evaluate(async change => {
    const id = localStorage.getItem("sillok-unlock-id");
    const db = await new Promise<IDBDatabase>((resolve, reject) => {
      const request = indexedDB.open("sillok-browser");
      request.onsuccess = () => resolve(request.result);
      request.onerror = () => reject(request.error);
    });
    const tx = db.transaction("vault", change ? "readwrite" : "readonly");
    const store = tx.objectStore("vault");
    const result = await new Promise<{ count: number; id: string | null; until: number; issued: number; protected: boolean }>((resolve, reject) => {
      const request = store.getAll(IDBKeyRange.bound("unlock/", "unlock/~"));
      request.onsuccess = () => {
        const entry = request.result[0] as { id: string; key: CryptoKey; issued: number; until: number; wrapped: string } | undefined;
        if (entry && change) {
          // A modified but still plausible duration must fail authentication.
          entry.until = entry.issued + 8 * 3600_000;
          store.put(entry, "unlock/" + entry.id);
        }
        tx.oncomplete = () => resolve({ count: request.result.length, id, issued: entry?.issued ?? 0, until: entry?.until ?? 0,
          protected: !!entry && entry.key instanceof CryptoKey && !entry.key.extractable && entry.key.usages.join() === "sign" &&
            entry.wrapped.length > 40 && Object.keys(entry).sort().join() === "id,issued,key,until,wrapped" });
      };
      tx.onabort = () => reject(tx.error);
    });
    db.close();
    return result;
  }, tamper);
}

test("a trusted browser reopens offline for 24 hours and Lock now removes its grant", async ({ page, context }) => {
  await expect(duration(page)).toHaveValue("24");
  if (shots) await page.screenshot({ path: shots + "/unlock.png" });
  await unlock(page);
  const grant = await record(page);
  expect(grant.count).toBe(1);
  expect(grant.protected).toBe(true);
  expect(grant.until - grant.issued).toBe(24 * hour);
  await page.evaluate(() => navigator.serviceWorker.ready.then(() => true));
  await context.setOffline(true);
  for (let i = 0; i < 4; i++) {
    // Force an outstanding visibility request just before the next document takes over.
    await page.evaluate(() => window.addEventListener("beforeunload", () =>
      document.dispatchEvent(new Event("visibilitychange")), { once: true }));
    await page.reload();
    await expect(work(page)).toBeVisible();
    expect(await record(page)).toEqual(grant);
  }
  await page.close();
  const again = await context.newPage();
  await again.goto("/");
  await expect(work(again)).toBeVisible();
  expect(await record(again)).toEqual(grant);
  await button(again, "Settings").click();
  await button(again, "Security").click();
  await expect(again.getByText(/^Unlocked until/)).toBeVisible();
  await button(again, "Lock now").click();
  await expect(field(again)).toBeVisible();
  await expect.poll(async () => (await record(again)).count).toBe(0);
  await again.reload();
  await expect(field(again)).toBeVisible();
  await expect(work(again)).toHaveCount(0);
});

test("reloading during automatic unlock keeps the original deadline", async ({ page }) => {
  await unlock(page);
  const before = await record(page);
  await page.addInitScript(() => {
    if (sessionStorage.getItem("paused-once")) return;
    const Constructor = window.Worker;
    window.Worker = class extends Constructor {
      constructor(url: string | URL, options?: WorkerOptions) {
        super(url, options);
        if (options?.name !== "sillok") return;
        // Hold the first restore reply so navigation always hits a pending unlock,
        // even with a tiny vault and a fast worker.
        this.addEventListener("message", (event: MessageEvent<{ value?: { grant?: unknown } }>) => {
          if (!event.data.value?.grant) return;
          event.stopImmediatePropagation();
          sessionStorage.setItem("paused-once", "1");
          document.documentElement.dataset["restoring"] = "true";
        });
      }
    };
  });
  await page.reload();
  await expect(page.locator("html")).toHaveAttribute("data-restoring", "true");
  await expect(work(page)).toHaveCount(0);
  await page.reload();
  await expect(work(page)).toBeVisible();
  expect(await record(page)).toEqual(before);
});

test("Settings uses one detail panel and a compact selector, exports never carry trust", async ({ page }) => {
  await unlock(page);
  const grant = await record(page);
  await button(page, "Settings").click();
  await expect(button(page, "Sign in to sync")).toBeVisible();
  const nav = page.getByRole("navigation", { name: "Settings sections" });
  await nav.getByRole("button", { name: "Appearance" }).click();
  await expect(button(page, "Sign in to sync")).toBeHidden();
  await page.getByLabel("Compact rows").check();
  if (shots) await page.screenshot({ path: shots + "/settings.png" });
  await page.setViewportSize({ width: 360, height: 740 });
  const select = page.getByRole("combobox", { name: "Settings section", exact: true });
  await expect(select).toHaveValue("appearance");
  await select.selectOption("security");
  await expect(page.getByText(/^Unlocked until/)).toBeVisible();
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(360);
  if (shots) await page.screenshot({ path: shots + "/settings-compact.png" });
  await select.selectOption("appearance");
  await expect(page.getByLabel("Compact rows")).toBeChecked();
  await select.selectOption("storage");
  const response = page.waitForEvent("download");
  await button(page, "Export encrypted vault").click();
  const file = await readFile(await (await response).path());
  for (const privateValue of [grant.id, password, title]) {
    if (!privateValue) throw new Error("Missing test fixture");
    expect(file.includes(privateValue)).toBe(false);
  }
  await page.setViewportSize({ width: 1200, height: 810 });
  await button(page, "Back to Today").click();
  await expect(button(page, "Tree")).toHaveAttribute("aria-pressed", "true");
  await button(page, "List").click();
  await expect(button(page, "List")).toHaveAttribute("aria-pressed", "true");
  await page.reload();
  await expect(work(page)).toBeVisible();
  await expect(button(page, "List")).toHaveAttribute("aria-pressed", "true");
  expect(await record(page)).toEqual(grant);
});

test("a suspended page locks before handling the next action after its fixed deadline", async ({ page }) => {
  await unlock(page, "1");
  const grant = await record(page);
  expect(grant.until - grant.issued).toBe(hour);
  await page.clock.setFixedTime(new Date(grant.until + 1));
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await expect(field(page)).toBeVisible();
  await expect(work(page)).toHaveCount(0);
  await expect.poll(async () => (await record(page)).count).toBe(0);
  await page.reload();
  await expect(field(page)).toBeVisible();
});

test("an altered grant fails closed and a shared device can unlock without a grant", async ({ page }) => {
  await unlock(page);
  await record(page, true);
  await page.reload();
  await expect(field(page)).toBeVisible();
  await expect(page.getByText(/trusted unlock ended/)).toBeVisible();
  await expect(work(page)).toHaveCount(0);
  await unlock(page, "0");
  expect((await record(page)).count).toBe(0);
  await page.reload();
  await expect(field(page)).toBeVisible();
});

test("a second tab cannot take ownership and can immediately end trust for all tabs", async ({ page, context }) => {
  await unlock(page, "8");
  const before = await record(page);
  const second = await context.newPage();
  await second.goto("/");
  await expect(button(second, "Lock all tabs")).toBeVisible();
  await expect(work(second)).toHaveCount(0);
  expect(await record(second)).toEqual(before);
  await button(second, "Lock all tabs").click();
  await expect(field(page)).toBeVisible();
  await expect(work(page)).toHaveCount(0);
  await expect.poll(async () => (await record(second)).count).toBe(0);
  await second.reload();
  await expect(field(second)).toBeVisible();
});
