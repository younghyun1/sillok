import { expect, test, type Browser, type Page } from "@playwright/test";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { stat } from "node:fs/promises";
import { isAbsolute, resolve } from "node:path";
import { createInterface } from "node:readline";

const exe = process.env["SILLOK_ARCHIVE_LAB"];
const previous = process.env["SILLOK_PREVIOUS_WEB"];
const reversed = process.env["SILLOK_REVERSED"] === "1";
const count = Number(process.env["SILLOK_ARCHIVE_ROWS"] ?? "14729");
const button = (page: Page, name: string) => page.getByRole("button", { name, exact: true });
const password = "Synthetic local browser archive test only";

async function setup(page: Page, origin: string, login: () => Promise<[string, string, string]>) {
  if (previous) {
    await page.context().route(origin + "/**", route => {
      const path = new URL(route.request().url()).pathname;
      if (path === "/") return route.fulfill({ path: resolve(previous, "index.html"), contentType: "text/html" });
      if (/^\/assets\/[a-zA-Z0-9._-]+\.(js|css|wasm)$/.test(path))
        return route.fulfill({ path: resolve(previous, path.slice(1)) });
      return route.continue();
    });
  }
  await page.goto(origin);
  await page.getByLabel("New local password").fill(password);
  await page.getByLabel("Confirm password").fill(password);
  const kit = page.getByLabel("New recovery kit");
  await expect(kit).toHaveText(/^[A-Z2-7]{52}$/);
  await page.getByLabel("Final eight characters").fill((await kit.innerText()).slice(-8));
  await button(page, "Create vault").click();
  await button(page, "Settings").click();
  await button(page, "Sign in to sync").click();
  const popup = page.context().waitForEvent("page");
  await page.getByRole("link", { name: /Continue at/ }).click();
  const other = await popup;
  const choose = button(other, "Use password and code");
  // Browsers without WebAuthn go straight to the password form.
  await expect(choose.or(other.getByLabel("Account name")).first()).toBeVisible();
  if (await choose.isVisible()) await choose.click();
  const [account, pass, otp] = await login();
  await other.getByLabel("Account name").fill(account);
  await other.getByLabel("Account password").fill(pass);
  await other.getByLabel("Authenticator code").fill(otp);
  await button(other, "Sign in").click();
  await page.bringToFront();
  await expect(button(page, "Verify again")).toBeVisible();
  if (!previous) await button(page, "This device").click();
  return page.locator("code").filter({ hasText: /^sillok2\/device\// }).innerText();
}

async function accept(page: Page, proof: string, destination: "work" | "personal") {
  await page.getByLabel("Approval code").fill(proof);
  await expect(page.getByText(/Verified invitation · Full history · owner/)).toBeVisible();
  await page.getByRole("combobox", { name: "Destination" }).selectOption(destination);
  await expect(page.getByLabel("Name on this device")).toHaveValue(destination === "work" ? "Work" : "Personal");
  await button(page, "Accept").click();
  await button(page, "Confirm").click();
}

/** A fresh local identity must import the signed membership before it sees a single Work row. */
async function validate(page: Page) {
  await button(page, "History").click();
  await button(page, "All items").click();
  const flat = button(page, "List");
  await expect(flat).toBeVisible();
  if (await flat.getAttribute("aria-pressed") !== "true") await flat.click();
  const list = page.getByRole("navigation", { name: "List pages" });
  await list.getByLabel("Items per page").selectOption("16");
  const pages = Math.ceil(count / 16);
  await expect(list).toContainText("Page 1 of " + pages);
  const rows = page.locator(".row-open");
  await expect(rows).toHaveCount(16);
  await expect(rows.first()).toContainText("Archive row");
  const first = await rows.allTextContents();
  const bounds = async () => list.getByLabel("Next page").evaluate(element => {
    const { x, y, width, height } = element.getBoundingClientRect();
    return [x, y, width, height].map(Math.round);
  });
  const initial = await bounds();
  await list.getByRole("button", { name: "Page 3", exact: true }).click();
  await expect(list.getByLabel("Page 3", { exact: true })).toHaveAttribute("aria-current", "page");
  expect(await bounds()).toEqual(initial);
  const input = list.getByLabel("Go to page");
  await input.fill(String(pages));
  await input.press("Enter");
  await expect(list).toContainText("Page " + pages + " of " + pages);
  await expect(rows).toHaveCount(count % 16 || 16);
  await expect(rows.last()).toContainText(/Review|Zürich/);
  await expect(list.getByLabel("Last page")).toBeDisabled();
  expect(await bounds()).toEqual(initial);
  expect((await rows.allTextContents()).every(text => !first.includes(text))).toBe(true);
  await list.getByLabel("First page").click();
  await expect(rows).toHaveText(first);
  await list.getByLabel("Last page").click();
  await expect(list).toContainText("Page " + pages + " of " + pages);
}

async function restore(browser: Browser, origin: string, path: string) {
  const restored = await browser.newContext({ ignoreHTTPSErrors: true, serviceWorkers: "block" });
  try {
    const page = await restored.newPage();
    await page.goto(origin);
    await button(page, "Restore an export").click();
    await page.getByLabel("Encrypted export").setInputFiles(path);
    await page.getByLabel("Local password", { exact: true }).fill(password);
    await button(page, "Restore").click();
    await validate(page);
    await button(page, "Settings").click();
    await expect(button(page, "Sign in to sync")).toBeVisible();
    await page.reload();
    await page.getByLabel("Local password", { exact: true }).fill(password);
    await button(page, "Unlock").click();
    await validate(page);
  } finally { await restored.close(); }
}

test("pair two private archives, receive a large history, reopen and restore its encrypted backup", async ({ browser }) => {
  if (!exe || !isAbsolute(exe) || !Number.isInteger(count) || count < 100 || count > 20_000)
    throw new Error("Invalid lab configuration");
  test.setTimeout(1_200_000);
  const assets = resolve(process.env["SILLOK_ARCHIVE_ASSETS"] ?? "dist");
  const processStart = performance.now();
  const lab = spawn(exe, ["preview", assets, "--compatible", "--archive-rows", String(count)], { stdio: ["pipe", "pipe", "inherit"] });
  const exit = once(lab, "exit");
  const lines = createInterface({ input: lab.stdout });
  const reader = lines[Symbol.asyncIterator]();
  async function receive<T>(): Promise<T> {
    const next = await reader.next();
    if (next.done) throw new Error("Loopback fixture ended");
    return JSON.parse(next.value) as T;
  }
  const context = await browser.newContext({ ignoreHTTPSErrors: true, serviceWorkers: "block" });
  let complete = false;
  try {
    const origin = await receive<string>();
    if (!/^https:\/\/localhost:\d+$/.test(origin)) throw new Error("Expected a loopback listener");
    const page = await context.newPage();
    const ready = performance.now();
    const device = await setup(page, origin, () => {
      lab.stdin.write("login\n");
      return receive<[string, string, string]>();
    });
    lab.stdin.write(device + "\n");
    const [work, personal] = await receive<[string, string]>();
    if (!previous) await button(page, "Account").click();
    await button(page, "Sync now").click();
    if (previous && reversed) await expect(page.locator(".toast")).toContainText("Updated");
    async function upgrade(): Promise<void> {
      await button(page, "Lock Vault").click();
      await context.unrouteAll({ behavior: "wait" });
      await page.reload();
      await page.getByLabel("Local password", { exact: true }).fill(password);
      await page.getByLabel("Keep unlocked on this browser").selectOption("0");
      await button(page, "Unlock").click();
      await button(page, "Settings").click();
      await expect(button(page, "Verify again")).toBeVisible();
      await button(page, "This device").click();
      await expect(page.locator("#this-device code")).toHaveText(device);
      await button(page, "Account").click();
    }
    if (previous && !reversed) {
      // Upgrade a signed-in device with both grants waiting. Never issue a new address.
      const codes = page.getByLabel("Approval code");
      await expect(codes.first()).toBeVisible();
      const invitations = page.locator("#invitations");
      if (await invitations.count()) await expect(invitations).toContainText("2 pending");
      else await expect(codes).toHaveCount(2);
      await upgrade();
    }
    if (!previous || !reversed) await page.getByRole("button", { name: /^Invitations/ }).click();
    await expect(page.locator("#invitations")).toContainText("2 pending");
    await page.getByLabel("Approval code").fill(device);
    await expect(page.getByText(/No matching invitation/)).toBeVisible();
    await expect(button(page, "Accept")).toHaveCount(0);
    await accept(page, personal, reversed ? "work" : "personal");
    await expect(page.locator("#invitations")).toContainText("1 pending");
    let logged = 0;
    context.on("response", response => {
      if (!response.url().endsWith("/ack") || response.request().method() !== "POST") return;
      const position = (response.request().postDataJSON() as { position: number }).position;
      if (position < logged + 2048 && position !== count) return;
      logged = position;
      console.log("Archive checkpoint", position, "of", count);
    });
    const receipt = context.waitForEvent("response", { timeout: count > 1000 ? 780_000 : 15_000, predicate: response =>
      response.url().endsWith("/ack") && response.request().method() === "POST" &&
      (response.request().postDataJSON() as { position: number }).position === count });
    const start = performance.now();
    await accept(page, work, reversed ? "personal" : "work");
    await expect(page.locator("#invitations")).toHaveCount(0);
    if (previous && reversed) {
      // Reproduce the deployed failure before upgrading the same IndexedDB vault in place.
      await expect(page.locator(".sync-label")).toContainText("Sync paused");
      await expect(page.getByText(/Verification failed/).first()).toBeVisible();
      expect(logged).toBe(0);
      await upgrade();
      await button(page, "Sync now").click();
    }
    const applied = await receipt;
    expect(applied.status()).toBe(200);
    const sync = performance.now();
    await expect(page.locator(".sync-label")).not.toContainText("/");
    await expect(page.locator(".sync-label")).not.toContainText("Sync paused");
    await page.getByRole("navigation", { name: "Settings sections" }).getByRole("button", { name: "Archives" }).click();
    const archive = page.getByRole("combobox", { name: "Archive", exact: true });
    await archive.selectOption({ label: "Work · work" });
    await expect(page.locator(".sync-info")).toContainText(count.toLocaleString() + " changes saved");
    await archive.selectOption({ label: "Personal · personal" });
    await expect(page.locator(".sync-info")).toContainText("0 changes saved");
    await button(page, "Account").click();
    await button(page, "View Work items").click();
    await expect(page.locator(".row-open").first()).toContainText("Archive row");
    await expect(button(page, "All items")).toHaveAttribute("aria-pressed", "true");
    await validate(page);
    const stored = await page.evaluate(() => new Promise<{ total: number; version: number }>((resolve, reject) => {
      const db = indexedDB.open("sillok-browser", 1);
      db.onerror = () => reject(new Error("missing browser store"));
      db.onsuccess = () => {
        const request = db.result.transaction("vault").objectStore("vault").get("root");
        request.onsuccess = () => {
          const result = request.result as { raw: string; total: number };
          resolve({ total: result.total, version: (JSON.parse(result.raw) as { version: number }).version });
          db.result.close();
        };
      };
    }));
    if (count >= 10_000) expect(stored.total).toBeGreaterThan(2048);
    expect(stored.version).toBe(stored.total > 2048 ? 2 : 1);
    await page.reload();
    await page.getByLabel("Local password", { exact: true }).fill(password);
    const opening = performance.now();
    await button(page, "Unlock").click();
    await expect(button(page, "History")).toBeVisible({ timeout: 120_000 });
    const reopened = performance.now();
    await validate(page);
    // The persisted browser grant must survive a full remote history on the same device.
    await page.reload();
    await expect(button(page, "History")).toBeVisible({ timeout: 120_000 });
    await validate(page);
    await button(page, "Settings").click();
    await button(page, "Offline storage").click();
    const download = page.waitForEvent("download", { timeout: 120_000 });
    await button(page, "Export encrypted vault").click();
    const path = await (await download).path();
    const bytes = (await stat(path)).size;
    await button(page, "Account").click();
    await button(page, "Sign out").click();
    await button(page, "Confirm").click();
    await expect(page.getByLabel("Local password", { exact: true })).toBeVisible();
    await page.reload();
    await expect(page.getByLabel("Local password", { exact: true })).toBeVisible();
    expect(await page.evaluate(() => localStorage.getItem("sillok-unlock-id"))).toBeNull();
    const metrics = { rows: count, ...stored, bytes, setupMs: Math.round(ready - processStart),
      syncMs: Math.round(sync - start), reopenMs: Math.round(reopened - opening) };
    console.log("Archive fixture", JSON.stringify(metrics));
    await restore(browser, origin, path);
    complete = true;
  } finally {
    await context.close();
    lab.stdin.end(complete ? "done\n" : "cancel\n");
    lines.close();
    const [code] = await exit;
    if (complete) expect(code).toBe(0);
  }
});
