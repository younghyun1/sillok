import { expect, test, type Page } from "@playwright/test";

const button = (page: Page, name: string) => page.getByRole("button", { name, exact: true });
const title = "Drink a glass of water";
const shots = process.env["SILLOK_CHECKIN_SCREENSHOTS"];

test.beforeEach(async ({ page }) => {
  test.skip(process.env["SILLOK_EXAMPLE"] !== "1");
  await page.goto("/");
  await expect(page.getByText(title).first()).toBeVisible();
});

test("a single chore reveals gaps and opens only that timeline, including on a phone", async ({ page }) => {
  await button(page, "Insights").click();
  const rows = page.locator("button.chore-row");
  await expect(rows).toHaveCount(5);
  await expect(page.locator(".strip-day")).toHaveCount(14);
  const water = rows.filter({ hasText: title });
  await expect(water.locator(".chore-mark")).toHaveCount(14);
  await expect(water).toContainText(/days checked in/);
  await expect(rows.locator('[data-mark="gap"]').first()).toBeVisible();
  if (shots) await page.screenshot({ path: shots + "/web-checkins.png" });
  await page.getByRole("combobox", { name: "Range", exact: true }).selectOption("28");
  await water.focus();
  await page.keyboard.press("Enter");
  const heading = page.getByRole("heading", { name: title, exact: true });
  await expect(heading).toBeFocused();
  const calendar = page.locator(".months");
  await expect(calendar.getByRole("button")).toHaveCount(28);
  await expect(calendar.locator('[data-mark="done"]').first()).toBeVisible();
  await expect(calendar.getByRole("button", { name: /Gap/ }).first()).toBeVisible();
  await expect(calendar.locator('button[tabindex="0"]')).toHaveCount(1);
  const dates = calendar.getByRole("button");
  for (const i of [0, 7, 8, 9, 10, 17, 16]) {
    const date = dates.nth(i);
    await date.hover();
    await expect(date).toHaveAttribute("data-current", "true");
    await expect(date).toHaveCSS("outline-width", "2px");
    await expect(calendar.locator('button[data-current="true"]')).toHaveCount(1);
  }
  await heading.hover();
  await expect(calendar.locator("button:hover")).toHaveCount(0);
  await expect(dates.nth(16)).not.toHaveCSS("outline-width", "2px");
  if (shots) await page.screenshot({ path: shots + "/web-chore.png" });
  await page.setViewportSize({ width: 360, height: 800 });
  await expect(heading).toBeVisible();
  await expect(calendar.getByRole("button").first()).toBeInViewport();
  expect(await page.evaluate(() => document.body.scrollWidth)).toBeLessThanOrEqual(360);
  if (shots) await page.screenshot({ path: shots + "/web-chore-small.png" });
  const cells = calendar.getByRole("button");
  await expect(calendar.locator(".mark-date")).toHaveCount(28);
  await cells.last().focus();
  await page.keyboard.press("ArrowUp");
  await expect(cells.nth(20)).toBeFocused();
  await page.keyboard.press("Home");
  await expect(cells.first()).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await expect(cells.nth(7)).toBeFocused();
  await page.getByRole("button", { name: /Last gap/ }).click();
  const rail = page.getByRole("complementary", { name: "Timeline" });
  await expect(rail).toBeVisible();
  await expect(rail.locator(".tick-item")).toHaveCount(1);
  await expect(rail.locator(".tick-item")).toContainText(title);
  await rail.locator(".rail-toggle").click();
  await button(page, "Check-ins").click();
  await expect(heading).toBeVisible();
  await expect(page.getByRole("combobox", { name: "Range", exact: true })).toHaveValue("28");
  await button(page, "All check-ins").click();
  await expect(water).toBeFocused();
  await expect(rows).toHaveCount(5);
  expect(await page.evaluate(() => document.body.scrollWidth)).toBeLessThanOrEqual(360);
});

test("a quick chore can keep two local times and a weekend schedule", async ({ page }) => {
  await page.keyboard.press("Control+Shift+n");
  await page.getByLabel("Title", { exact: true }).fill("Read one page after breakfast");
  await page.getByLabel("Repeat", { exact: true }).selectOption("Weekly");
  await button(page, "Weekend").click();
  await expect(button(page, "Weekend")).toHaveAttribute("aria-pressed", "true");
  await page.getByLabel("Time", { exact: true }).fill("09:00");
  await button(page, "Add time").click();
  const next = page.getByLabel("New time", { exact: true });
  await expect(next).toBeFocused();
  await page.keyboard.press("Control+Enter");
  await expect(page.getByRole("dialog")).toBeVisible();
  await next.fill("15:30");

  await expect(page.getByLabel("Time 2", { exact: true })).toBeFocused();
  await page.getByLabel("Time 1", { exact: true }).fill("08:15");
  await expect(page.getByLabel("Time 2", { exact: true })).toHaveValue("15:30");
  await expect(page.locator(".preview-body")).toContainText("08:15");
  await button(page, "Save").click();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await button(page, "Insights").click();
  await expect(page.locator(".chore-row").filter({ hasText: "Read one page after breakfast" })).toBeVisible();
});
