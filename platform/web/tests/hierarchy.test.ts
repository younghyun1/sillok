import { strict as assert } from "node:assert";
import { test } from "node:test";
import { adjacent, branchLimit, changes, columns, firstPage } from "../src/hierarchy.ts";
import type { Query } from "../src/model.ts";

function row(item: string, parent: string | null, depth: number, number: number, archive = "work") {
  const page = number ? { number, pages: 3, total: 17 } : undefined;
  return { key: { archive, item }, parent, node: { depth, continuations: 0, children: 17, ...(page && { page }) } };
}

test("tree lines preserve older siblings through wrapped rows and page controls", () => {
  const node = { depth: 3, continuations: 5, children: 10 };
  assert.deepEqual(columns(node), ["line", "blank", "tee"]);
  assert.deepEqual(columns(node, true), ["line", "blank", "line"]);
  assert.deepEqual(columns({ ...node, continuations: 1 }), ["line", "blank", "elbow"]);
  assert.deepEqual(columns({ ...node, depth: 0 }), []);
  assert.equal(columns({ ...node, depth: branchLimit, continuations: 0x8000 }).at(-1), "tee");
});

test("repaging a branch drops descendants and preserves the same ID in another archive", () => {
  const a = row("1", null, 0, 1);
  const b = row("2", "1", 1, 2);
  const c = row("3", "2", 2, 0);
  const other = row("1", null, 0, 3, "personal");
  const rows = [other, a, b, c];
  const retained = { key: other.key, number: 3 };
  assert.deepEqual(changes(rows, a.key, null), { expanded: [retained] });
  assert.deepEqual(changes(rows, a.key, 2), { expanded: [retained, { key: a.key, number: 2 }] });
  assert.deepEqual(adjacent(rows, b, true), c.key);
  assert.deepEqual(adjacent(rows, b, false), a.key);
  assert.equal(adjacent(rows, other, true), undefined);
  assert.equal(adjacent(rows, c, true), undefined);
});

test("the branch cap is reversible without automatically folding other branches", () => {
  const rows = Array.from({ length: branchLimit }, (_, i) => row(String(i), null, 0, 1));
  const next = row("next", null, 0, 0);
  assert.equal(changes([...rows, next], next.key, 1), undefined);
  assert.equal(changes(rows, { archive: "work", item: "1" }, null)?.expanded.length, branchLimit - 1);
});

test("an outline starts fresh on a new scope and never conceals search or saved results", () => {
  const key = { archive: "work", item: "one" };
  const old: Query = { pane: "all", archive: null, category: null, text: "", date: "2026-12-21", zone: "UTC",
    parent: null, view: null, after: null, number: 3, limit: 16, outline: { expanded: [{ key, number: 2 }] } };
  assert.deepEqual(firstPage(old, { pane: "history" }, false).outline, { expanded: [] });
  assert.equal(firstPage(old, { category: "active" }, false).number, 1);
  for (const input of [{ view: key }, { parent: key }, { only: key }, { text: "first" }]) {
    assert.equal(firstPage(old, input, false).outline, null);
  }
  assert.equal(firstPage(old, {}, true).outline, null);
  assert.deepEqual(firstPage(old, { pane: "today" }, false).outline, { expanded: [], preview: true });
  assert.equal(firstPage(old, { pane: "today" }, true).outline, null);
  assert.equal(firstPage(old, { pane: "upcoming" }, false).outline, null);
});
