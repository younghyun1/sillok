import { expect, test, type Page } from "@playwright/test";
import { inspectBundle, reopen } from "./offline.ts";
import { enroll, manage } from "./signin.ts";
import { readFile } from "node:fs/promises";
const demo = process.env["SILLOK_EXAMPLE"] === "1";
const secret = "These synthetic rows belong in the disposable test";
const marker = "Sillok synthetic plain text 42d93";
const action = (page: Page, name: string) => page.getByRole("button", { name, exact: true });

async function create(page: Page): Promise<string> {
  await page.goto("/");
  return finishCreation(page);
}

async function finishCreation(page: Page): Promise<string> {
  await page.getByLabel("New local password").fill(secret);
  await page.getByLabel("Confirm password").fill(secret);
  const kit = page.getByLabel("New recovery kit");
  await expect(kit).toHaveText(/^[A-Z2-7]{52}$/);
  const key = await kit.innerText();
  await page.getByLabel("Final eight characters").fill(key.slice(-8));
  await action(page, "Create vault").click();
  await expect(page.getByRole("heading", { name: "Today", exact: true })).toBeVisible();
  return key;
}

async function capture(page: Page, title = marker): Promise<void> {
  await page.keyboard.press("Control+n");
  await page.getByLabel("Title", { exact: true }).fill(title);
  await page.keyboard.press("Control+Enter");
  await expect(page.getByText(title, { exact: true }).first()).toBeVisible();
}

test("an offline change survives reload, recovery, export and read-only opening", async ({ page, context }) => {
  test.skip(demo);
  const recovery = await create(page);
  await capture(page);
  await inspectBundle(page);
  await context.setOffline(true);
  const samples = Number(process.env["SILLOK_SAMPLES"] ?? "1");
  if (!Number.isSafeInteger(samples) || samples < 1 || samples > 100) throw new Error("Use 1 to 100 samples");
  for (let index = 0; index < samples; index++) await reopen(page, secret, marker);
  await context.setOffline(false);
  await action(page, "Lock Vault").click();
  await action(page, "Use recovery kit").click();
  await page.getByLabel("Previous recovery kit").fill(recovery);
  await page.getByLabel("New local password").fill(secret + " changed");
  await page.getByLabel("Confirm password").fill(secret + " changed");
  await expect(page.getByLabel("New recovery kit")).toHaveText(/^[A-Z2-7]{52}$/);
  await page.getByLabel("Final eight characters").fill((await page.getByLabel("New recovery kit").innerText()).slice(-8));
  await action(page, "Recover vault").click();
  await action(page, "Settings").click();
  await action(page, "Offline storage").click();
  const start = page.waitForEvent("download");
  await action(page, "Export encrypted vault").click();
  const file = await start;
  const encrypted = await readFile(await file.path());
  expect(encrypted.includes(marker)).toBe(false);
  expect(encrypted.includes(secret)).toBe(false);
  expect(encrypted.includes(recovery)).toBe(false);
  expect(encrypted.includes("SQLite format 3")).toBe(false);
  await action(page, "Lock Vault").click();
  await action(page, "Read an export").click();
  await page.getByLabel("Encrypted export").setInputFiles({
    name: "synthetic.sillok", mimeType: "application/octet-stream", buffer: encrypted,
  });
  await page.getByLabel("Local password").fill(secret + " changed");
  await action(page, "Open read-only").click();
  await expect(page.getByText(marker, { exact: true }).first()).toBeVisible();
  await expect(action(page, "Add task")).toHaveCount(0);
});

test("a stopped worker stays closed until Retry and restores the durable revision", async ({ page }) => {
  test.skip(demo);
  await page.addInitScript(() => {
    let starts = 0;
    const Constructor = window.Worker;
    window.Worker = class extends Constructor {
      constructor(url: string | URL, options?: WorkerOptions) {
        super(url, options);
        if (options?.name !== "sillok") return;
        document.documentElement.dataset["starts"] = String(++starts);
        if (starts === 1) queueMicrotask(() => this.dispatchEvent(new ErrorEvent("error")));
        window.addEventListener("sillok-fault", () => this.dispatchEvent(new MessageEvent("messageerror")), { once: true });
      }
    };
  });
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Vault closed" })).toBeVisible();
  const root = page.locator("html");
  await expect(root).toHaveAttribute("data-starts", "1");
  await action(page, "Retry").click();
  await expect(root).toHaveAttribute("data-starts", "2");
  const password = page.getByLabel("New local password");
  await password.fill(secret);
  await action(page, "Read an export").click();
  await expect(page.getByLabel("Local password", { exact: true })).toHaveValue("");
  await action(page, "Back").click();
  await finishCreation(page);
  await capture(page);
  await page.evaluate(() => window.dispatchEvent(new Event("sillok-fault")));
  await expect(page.getByRole("heading", { name: "Vault closed" })).toBeVisible();
  await expect(page.getByText(marker, { exact: true })).toHaveCount(0);
  await expect(root).toHaveAttribute("data-starts", "2");
  await action(page, "Retry").click();
  await page.getByLabel("Local password", { exact: true }).fill(secret);
  await action(page, "Unlock").click();
  await expect(page.getByText(marker, { exact: true }).first()).toBeVisible();
  await expect(root).toHaveAttribute("data-starts", "3");
});

test("completed tasks remain inspectable and keyboard undo restores the exact item", async ({page}) => {
  test.skip(demo);
  await create(page);
  await capture(page);
  const close = action(page, "Complete " + marker);
  await close.click();
  await expect(close).toHaveCount(0);
  const summary = page.locator(".finished summary");
  await expect(summary).toContainText("Done today · 1");
  const cleared = page.getByRole("heading", { name: "No open items" });
  await expect(cleared).toBeVisible();
  await summary.click();
  await expect(page.locator(".finished button")).toContainText("Completed · " + marker);
  await page.keyboard.press("Control+z");
  await expect(close).toBeVisible();
  await expect(summary).toHaveCount(0);
  await expect(cleared).toHaveCount(0);
  await close.click();
  await summary.click();
  await page.locator(".finished button").click();
  await expect(page.getByLabel("Title", {exact:true})).toHaveValue(marker);
});

test("Space acts once, follows the next row after commit and only selects in bulk mode", async ({ page }) => {
  test.skip(demo);
  await create(page);
  for (const title of ["First task", "Second task", "Third task"]) await capture(page, title);
  const rows = page.locator(".task-list .row-open");
  await expect(rows).toHaveCount(3);
  await rows.first().focus();
  const next = await rows.nth(1).getAttribute("id");
  await page.keyboard.down("Space");
  await expect(rows).toHaveCount(2);
  await expect(rows.first()).toHaveAttribute("id", String(next));
  await expect(rows.first()).toBeFocused();
  await page.keyboard.down("Space");
  await page.keyboard.up("Space");
  await action(page, "Select").click();
  await rows.first().focus();
  await page.keyboard.press("Space");
  await expect(page.locator(".bulk strong")).toHaveText("1 selected");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Shift+Space");
  await expect(page.locator(".bulk strong")).toHaveText("2 selected");
  await page.keyboard.press("Escape");
  await expect(page.locator(".bulk")).toHaveCount(0);
  await expect(page.locator(".task input")).toHaveCount(0);
  await expect(rows).toHaveCount(2);
  await expect(page.locator(".finished summary")).toContainText("Done today · 1");
});

test("one writer holds the profile and another tab can lock it", async ({ page, context }) => {
  test.skip(demo);
  await create(page);
  await capture(page);
  const other = await context.newPage();
  await other.goto("/");
  await other.getByLabel("Local password").fill(secret);
  await action(other, "Unlock").click();
  await expect(other.getByRole("alert")).toContainText("another tab");
  await action(other, "Lock all tabs").click();
  await expect(action(page, "Unlock")).toBeVisible();
  await other.getByLabel("Local password").fill(secret);
  await action(other, "Unlock").click();
  await expect(other.getByText(marker, { exact: true }).first()).toBeVisible();
});

test("passkey enrollment, encrypted sync, MFA, revocation and recovery", async ({ page, browserName }) => {
  const token = process.env["SILLOK_ENROLL"];
  test.skip(demo || !token || browserName !== "chromium");
  await create(page);
  await action(page, "Settings").click();
  const signup = await enroll(page, token ?? "");
  await action(page, "Archives").click();
  await action(page, "Publish encrypted archive").click();
  await action(page, "Confirm").click();
  await expect(action(page, "Rotate archive keys")).toBeVisible();
  await action(page, "Back to Today").click();
  // An applied position proves the worker committed the edit and the relay recorded its receipt.
  let inventories = 0;
  page.context().on("request", event => { if (event.url().endsWith("/v2/streams")) inventories++; });
  const [receipt] = await Promise.all([
    page.context().waitForEvent("response", response => {
      if (!response.url().endsWith("/ack") || response.request().method() !== "POST") return false;
      const cursor = response.request().postDataJSON() as { position?: number };
      return typeof cursor.position === "number" && cursor.position > 0;
    }),
    capture(page),
  ]);
  expect(receipt.status()).toBe(200);
  expect(await receipt.json()).toMatchObject({ devices: 1, applied: 1 });
  expect(inventories).toBeLessThan(5);
  await expect(page.locator(".sync-label")).toContainText("SSE");
  await manage(page, signup);
});

test("the isolated example supports capture, routine preview, insights and narrow layouts", async ({ page }) => {
  test.skip(!demo);
  await page.goto("/");
  await expect(page.getByText("Drink a glass of water").first()).toBeVisible();
  await capture(page);
  await action(page, "Add task").click();
  await action(page, "Chore").click();
  await page.getByLabel("Title", { exact: true }).fill("Test weekly calendar");
  await page.getByLabel("Repeat", { exact: true }).selectOption("Weekly");
  await expect(page.locator(".preview-body")).toContainText(/\d\d:\d\d/);
  await action(page, "Save").click();
  await action(page, "Insights").click();
  await expect(page.locator(".calendar-heatmap > button")).toHaveCount(91);
  await action(page, "Back to Today").click();
  const rail = page.getByRole("complementary", { name: "Timeline" });
  await rail.getByRole("button", { name: "Activity", exact: true }).click();
  await expect(rail.getByRole("button", { name: "Activity", exact: true })).toHaveAttribute("aria-pressed", "true");
  await action(page, "Upcoming").click();
  await expect(rail.getByRole("button", { name: "Activity", exact: true })).toHaveCount(0);
  await expect(rail.locator(".tick-item").filter({ hasText: "Test weekly calendar" }).first()).toBeVisible();
  await action(page, "Today").click();
  await rail.getByRole("button", { name: "Planned", exact: true }).click();
  await page.setViewportSize({ width: 390, height: 844 });
  await action(page, "Timeline").click();
  await expect(page.locator(".timeline")).toBeVisible();
  expect(await page.evaluate(() => document.body.scrollWidth)).toBeLessThanOrEqual(390);
});

test("Insights supports a full keyboard heatmap year and Monday-first hour grid", async ({ page }) => {
  test.skip(!demo);
  await page.goto("/");
  await action(page, "Insights").click();
  await page.getByRole("combobox", { name: "Range", exact: true }).selectOption("365");
  await expect(page.locator(".months .mark-date")).toHaveCount(365);
  await action(page, "Heatmap").click();
  const cells = page.locator(".calendar-heatmap > button");
  await expect(cells).toHaveCount(365);
  const stops = page.locator('.calendar-heatmap button[tabindex="0"]');
  await expect(stops).toHaveCount(1);
  await expect(stops).toHaveAttribute("aria-label", await cells.last().getAttribute("aria-label") ?? "");
  await stops.focus();
  await page.keyboard.press("ArrowLeft");
  await expect(cells.nth(357)).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await expect(cells.nth(358)).toBeFocused();
  await page.keyboard.press("Home");
  await expect(cells.first()).toBeFocused();
  await page.keyboard.press("End");
  await expect(cells.last()).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(action(page, "Open day")).toBeFocused();
  await page.locator("summary").filter({ hasText: "Day of week and hour" }).click();
  const rows = page.locator("table.hours tbody tr");
  await expect(rows).toHaveCount(7);
  const first = await page.locator(".calendar-heatmap > span").nth(1).innerText();
  await expect(rows.first().locator("th")).toHaveText(first);
  await rows.first().getByRole("button").first().focus();
  await page.keyboard.press("ArrowRight");
  await page.keyboard.press("ArrowDown");
  await expect(rows.nth(1).getByRole("button").nth(1)).toBeFocused();
  await expect(page.locator("details").filter({ has: page.locator("table.hours") }).locator("p")).toContainText("01:00");
  await expect(page.locator('table.hours button[tabindex="0"]')).toHaveCount(1);
  await page.setViewportSize({ width: 390, height: 844 });
  const day = cells.nth(351);
  const selected = (await day.getAttribute("aria-label"))?.slice(0, 10);
  if (!selected) throw new Error("Missing date");
  await day.focus();
  await expect.poll(() => day.evaluate(button => {
    const label = button.parentElement?.querySelector(".weekday");
    return !!label && label.getBoundingClientRect().right < button.getBoundingClientRect().left &&
      button.getBoundingClientRect().right <= document.documentElement.clientWidth;
  })).toBe(true);
  await page.keyboard.press("Enter");
  await expect(action(page, selected)).toHaveAttribute("aria-pressed", "true");
});

test("the mobile drawer holds focus until dismissal and reflows to desktop", async ({ page }) => {
  test.skip(!demo);
  await page.setViewportSize({ width: 320, height: 740 });
  await page.goto("/");
  await expect(page.getByText("Drink a glass of water").first()).toBeVisible();
  const nav = action(page, "Navigation");
  const add = action(page, "Add task");
  expect(await add.evaluate(button => button.scrollWidth <= button.clientWidth && button.clientHeight <= 46)).toBe(true);
  await nav.click();
  await expect(action(page, "Close navigation")).toBeFocused();
  await expect(page.locator("#content")).toHaveAttribute("inert", "");
  await page.keyboard.press("Escape");
  await expect(nav).toBeFocused();
  await nav.click();
  await page.setViewportSize({ width: 1200, height: 840 });
  await expect(add).toBeVisible();
  await expect(page.locator("#content")).not.toHaveAttribute("inert", "");
  await expect(page.getByRole("complementary", { name: "Workspace" })).toBeVisible();
});
