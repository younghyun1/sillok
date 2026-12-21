import { expect, test, type Page } from "@playwright/test";

const button = (page: Page, name: string) => page.getByRole("button", { name, exact: true });
const title = (page: Page) => page.getByLabel("Title", { exact: true });
const body = (page: Page) => page.getByLabel("Body", { exact: true });
const shots = process.env["SILLOK_NAVIGATION_SCREENSHOTS"];

test.beforeEach(async ({ page }) => {
  test.skip(process.env["SILLOK_EXAMPLE"] !== "1");
  await page.goto("/");
  await expect(page.getByText("Drink a glass of water").first()).toBeVisible();
});

async function create(page: Page, name: string, objective = false): Promise<void> {
  await page.keyboard.press("Control+n");
  await title(page).fill(name);
  if (objective) await button(page, "Objective").click();
  await page.keyboard.press("Control+Enter");
  await expect(title(page)).toHaveCount(0);
}

test("archive-wide parent search is short and a body survives reopening and search", async ({ page }) => {
  await button(page, "All tasks").click();
  for (let i = 1; i <= 8; i++) await create(page, "Objective number " + i, true);
  const subject = "Organize the studio";
  const content = "Buy paint\n\nIndigo3159 🎨\n한글";
  await page.keyboard.press("Control+n");
  await title(page).fill(subject);
  await body(page).fill(content);
  await page.getByText("Parent, tags and details", { exact: true }).click();
  await button(page, "Choose parent").click();
  const candidates = page.locator(".parent-matches button");
  await expect(candidates).toHaveCount(6);
  const pager = page.getByRole("navigation", { name: "Parent pages" });
  const position = await pager.boundingBox();
  await pager.getByRole("button", { name: "Page 2", exact: true }).click();
  await expect(pager).toContainText("Page 2");
  expect(await pager.boundingBox()).toEqual(position);
  await expect(candidates.first()).toBeVisible();
  await expect(candidates).not.toHaveCount(0);
  await page.getByLabel("Find a parent").fill("Objective number 1");
  await expect(candidates).toHaveCount(1);
  if (shots) await page.screenshot({ path: shots + "/web-body-parent.png" });
  await page.getByLabel("Find a parent").press("Enter");
  await expect(button(page, "Choose parent")).toContainText("Objective number 1");
  await body(page).press("Control+Enter");
  await expect(title(page)).toHaveCount(0);
  await page.keyboard.press("Control+k");
  await page.getByLabel("Search fields").selectOption("notes");
  await page.getByLabel("Search tasks").fill("Indigo3159");
  const found = page.locator(".row-open");
  await expect(found).toHaveCount(1);
  await expect(found).toContainText(subject);
  await found.click();
  await expect(body(page)).toHaveValue(content);
  await expect(button(page, "Choose parent")).toContainText("Objective number 1");
  await body(page).fill("🎨".repeat(2048));
  await expect(button(page, "Save")).toBeEnabled();
  await body(page).fill("a".repeat(2049));
  await expect(button(page, "Save")).toBeDisabled();
});

test("paging retains its place after searching and resets after a page size change", async ({ page }) => {
  await button(page, "All tasks").click();
  for (let i = 1; i <= 18; i++) await create(page, "Page sample " + i);
  const pager = page.getByRole("navigation", { name: "List pages" });
  const size = pager.getByLabel("Items per page");
  const rows = page.locator(".row-open");
  await size.selectOption("16");
  await expect(rows).toHaveCount(16);
  const first = await rows.allTextContents();
  await expect(pager.getByLabel("Previous page")).toBeDisabled();
  const at = async () => pager.getByLabel("Next page").evaluate(el => {
    const bounds = el.getBoundingClientRect();
    return [bounds.x, bounds.y, bounds.width, bounds.height].map(Math.round);
  });
  const before = await at();
  await pager.getByLabel("Next page").click();
  await expect(pager).toContainText("Page 2");
  await expect(rows.first()).toBeFocused();
  expect(await at()).toEqual(before);
  await expect(pager.getByLabel("Page 2", { exact: true })).toHaveAttribute("aria-current", "page");
  const later = await rows.allTextContents();
  await expect(page.locator(".group-title .count")).toHaveText(`17–${first.length + later.length} of ${first.length + later.length}`);
  expect(later.every(text => !first.includes(text))).toBe(true);
  await page.keyboard.press("Control+k");
  await page.getByLabel("Search tasks").fill("Impossible example 2348");
  await expect(rows).toHaveCount(0);
  await page.keyboard.press("Escape");
  await expect(pager).toContainText("Page 2");
  await expect(rows).toHaveText(later);
  await rows.first().focus();
  await page.keyboard.press("PageUp");
  await expect(pager).toContainText("Page 1");
  await expect(rows).toHaveText(first);
  await rows.first().focus();
  await page.keyboard.press("PageDown");
  await expect(pager).toContainText("Page 2");
  await expect(rows).toHaveText(later);
  await page.setViewportSize({ width: 360, height: 780 });
  await expect(pager.getByLabel("Go to page")).toBeVisible();
  await expect.poll(() => pager.evaluate(item => item.scrollWidth - item.clientWidth)).toBeLessThanOrEqual(1);
  const compact = await at();
  await pager.getByLabel("First page").click();
  await expect(rows).toHaveText(first);
  expect(await at()).toEqual(compact);
  const jump = pager.getByLabel("Go to page");
  await jump.fill("2");
  await jump.press("Enter");
  await expect(rows).toHaveText(later);
  expect(await at()).toEqual(compact);
  if (shots) await page.screenshot({ path: shots + "/web-page-narrow.png" });
  await page.setViewportSize({ width: 1360, height: 900 });
  if (shots) await page.screenshot({ path: shots + "/web-page.png" });
  await size.selectOption("32");
  await expect(pager).toContainText("Page 1");
  await expect(pager.getByLabel("Previous page")).toBeDisabled();
  await expect(rows.first()).toHaveText(first[0] ?? "");
});

test("a compact week and the date picker both run Monday to Sunday, then down", async ({ page }) => {
  await page.setViewportSize({ width: 340, height: 820 });
  const week = page.locator(".week-strip .week");
  await expect(week.locator("button span")).toHaveText(["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]);
  await button(page, "Go to date").click();
  const grid = page.locator(".date-grid");
  await expect(grid.locator("button:focus")).toHaveCount(1);
  const active = await grid.locator("button:focus").getAttribute("aria-label");
  const hovered = grid.locator("button:hover");
  for (const i of [0, 7, 10, 11, 12, 19]) {
    const day = grid.locator("button").nth(i);
    await day.hover();
    await expect(hovered).toHaveCount(1);
    await expect(hovered).toHaveAttribute("aria-label", await day.getAttribute("aria-label") ?? "");
    await expect(hovered).toHaveCSS("outline-width", "2px");
  }
  await page.mouse.move(2, 2);
  await expect(hovered).toHaveCount(0);
  await expect(grid.locator("button:focus")).toHaveAttribute("aria-label", active ?? "");
  const columns = await grid.locator("button").evaluateAll(days => days.map(day => {
    const rect = day.getBoundingClientRect();
    return { col: (new Date(day.getAttribute("aria-label") + "T12:00:00").getDay() + 6) % 7,
      x: Math.round(rect.left), y: Math.round(rect.top), right: rect.right };
  }));
  expect(new Set(columns.map(day => day.x)).size).toBe(7);
  for (const [index, day] of columns.entries()) {
    expect(day.x).toBeGreaterThanOrEqual(0);
    expect(day.right).toBeLessThanOrEqual(340);
    const prior = columns[index - 1];
    if (!prior) continue;
    if (!day.col) {
      expect(day.x).toBeLessThan(prior.x);
      expect(day.y).toBeGreaterThan(prior.y);
    } else {
      expect(day.y).toBe(prior.y);
      expect(day.x).toBeGreaterThan(prior.x);
    }
  }
  if (shots) await page.screenshot({ path: shots + "/web-compact-month.png" });
  await page.keyboard.press("Escape");
  await expect(button(page, "Go to date")).toBeFocused();
  await page.keyboard.press("Control+n");
  const due = page.getByLabel("Due date", { exact: true });
  await due.fill("2028-01-31");
  await button(page, "Choose due date").click();
  await expect(button(page, "2028-01-31")).toBeFocused();
  await page.keyboard.press("PageDown");
  await expect(button(page, "2028-02-29")).toBeFocused();
  await expect(due).toHaveValue("2028-01-31");
  await page.keyboard.press("Enter");
  await expect(due).toHaveValue("2028-02-29");
  await button(page, "Choose due date").click();
  await button(page, "Clear").click();
  await expect(due).toHaveValue("");
});

async function child(page: Page, name: string, parent: string, objective = false) {
  await page.keyboard.press("Control+n");
  await title(page).fill(name);
  if (objective) await button(page, "Objective").click();
  await page.getByText("Parent, tags and details", { exact: true }).click();
  await button(page, "Choose parent").click();
  const input = page.getByLabel("Find a parent");
  await input.fill(parent);
  // Press Enter before the debounced results arrive. A stale result must never win.
  await input.press("Enter");
  await expect(button(page, "Choose parent")).toContainText(parent);
  await body(page).press("Control+Enter");
  await expect(title(page)).toHaveCount(0);
}

test("Today shows an open tree in the list, with a layout separate from All tasks", async ({ page }) => {
  const tree = button(page, "Tree");
  const list = button(page, "List");
  const collapse = button(page, "Collapse all branches");
  await expect(tree).toHaveAttribute("aria-pressed", "true");
  await button(page, "All tasks").click();
  await list.click();
  await expect(list).toHaveAttribute("aria-pressed", "true");
  await create(page, "Home project", true);
  await child(page, "Measure the steps", "Home project");
  await button(page, "Today").first().click();
  await expect(tree).toHaveAttribute("aria-pressed", "true");
  const visible = page.locator(".task[data-depth='1']").filter({ hasText: "Measure the steps" });
  await expect(visible).toBeVisible();
  await expect(button(page, "Collapse 1 subtask for Home project")).toBeVisible();
  if (shots) await page.screenshot({ path: shots + "/web-today.png" });
  await collapse.click();
  await expect(visible).toHaveCount(0);
  await button(page, "Expand 1 subtask for Home project").click();
  await expect(visible).toBeVisible();
  await list.click();
  await expect(visible).toHaveCount(0);
  await expect(page.getByText("Measure the steps", { exact: true }).first()).toBeVisible();
  await tree.click();
  await expect(visible).toBeVisible();
  await page.setViewportSize({ width: 360, height: 760 });
  await expect(list).toBeVisible();
  await expect(tree).toBeVisible();
  await expect(visible).toBeVisible();
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(360);
  if (shots) await page.screenshot({ path: shots + "/web-today-compact.png" });
  await page.setViewportSize({ width: 1360, height: 900 });
  await button(page, "All tasks").click();
  await expect(list).toHaveAttribute("aria-pressed", "true");
});

test("tree navigation follows visible parents and pages only their direct children", async ({ page }) => {
  await page.setViewportSize({ width: 1360, height: 900 });
  await button(page, "All tasks").click();
  await expect(button(page, "Tree")).toHaveAttribute("aria-pressed", "true");
  const garden = "Garden project";
  const beds = "Plan the beds";
  const seeds = "Order seeds";
  await create(page, garden, true);
  await child(page, beds, garden, true);
  await child(page, seeds, beds);
  for (let i = 1; i <= 8; i++) await child(page, "Plant row " + i, garden);
  const entry = (name: string) => page.locator(".row-open").filter({ has: page.locator(".title-line", { hasText: name }) });
  const root = entry(garden);
  const parent = entry(beds);
  const leaf = entry(seeds);
  const toggle = button(page, "Expand 9 subtasks for " + garden);
  await expect(toggle).toBeVisible();
  await expect(parent).toHaveCount(0);
  const before = await root.boundingBox();
  await toggle.click();
  await expect(button(page, "Collapse 9 subtasks for " + garden)).toHaveAttribute("aria-expanded", "true");
  await expect(parent).toBeVisible();
  await expect(leaf).toHaveCount(0);
  const branch = page.getByRole("navigation", { name: "Subtasks of " + garden });
  await branch.getByRole("button", { name: "Page 2", exact: true }).click();
  await expect(entry("Plant row 8")).toBeVisible();
  await expect(parent).toHaveCount(0);
  await expect(page.getByRole("navigation", { name: "List pages" })).toContainText("Page 1");
  await branch.getByRole("button", { name: "Page 1", exact: true }).click();
  await expect(parent).toBeVisible();
  expect(await root.boundingBox()).toEqual(before);
  await root.focus();
  await page.keyboard.press("ArrowRight");
  await expect(parent).toBeFocused();
  await page.keyboard.press("ArrowRight");
  await expect(leaf).toBeVisible();
  await expect(parent).toBeFocused();
  await page.keyboard.press("ArrowRight");
  await expect(leaf).toBeFocused();
  await expect(page.locator('li[data-depth="2"]')).toContainText(seeds);
  const path = (name: string) => page.locator(".task").filter({ has: entry(name) })
    .locator(".tree-prefix .tree-column").evaluateAll(elements => elements.map(edge => edge.getAttribute("data-edge")));
  expect(await path(beds)).toEqual(["tee"]);
  expect(await path(seeds)).toEqual(["line", "elbow"]);
  expect(await path("Plant row 7")).toEqual(["elbow"]);
  await expect(page.locator(".branch-pages .branch-stem")).toHaveCount(1);
  await page.keyboard.press("ArrowLeft");
  await expect(parent).toBeFocused();
  if (shots) await page.screenshot({ path: shots + "/web-outline.png" });
  await page.setViewportSize({ width: 360, height: 780 });
  await expect.poll(() => page.locator("#content").evaluate(e => e.scrollWidth - e.clientWidth)).toBeLessThanOrEqual(1);
  const list = page.getByRole("navigation", { name: "List pages" });
  await expect.poll(() => list.evaluate(element => {
    const notice = document.querySelector(".toast");
    return !notice || notice.getBoundingClientRect().bottom < element.getBoundingClientRect().top;
  }), { timeout: 1000 }).toBe(true);
  if (shots) await page.screenshot({ path: shots + "/web-outline-narrow.png" });
  await page.setViewportSize({ width: 1360, height: 900 });
  await button(page, "Complete " + beds).click();
  await expect(button(page, "Reopen " + beds)).toBeVisible();
  await expect(leaf).toBeVisible();
  await button(page, "Complete " + garden).click();
  await expect(button(page, "Reopen " + garden)).toBeVisible();
  await expect(leaf).toBeVisible();
  await button(page, "Collapse all branches").click();
  await expect(parent).toHaveCount(0);
  await expect(leaf).toHaveCount(0);
  await button(page, "List").click();
  await expect(leaf.locator(".parent-context")).toHaveText(beds);
  await expect(parent.locator(".parent-context")).toHaveText(garden);
  await button(page, "History").click();
  await button(page, "All items").click();
  await expect(button(page, "List")).toHaveAttribute("aria-pressed", "true");
  await button(page, "Tree").click();
  await expect(toggle).toBeVisible();
  await expect(leaf).toHaveCount(0);
  await root.focus();
  await page.keyboard.press("ArrowRight");
  await expect(parent).toBeVisible();
  await expect(root).toBeFocused();
  await page.keyboard.press("ArrowLeft");
  await expect(parent).toHaveCount(0);
});
