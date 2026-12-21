import { strict as assert } from "node:assert";
import { test } from "node:test";
import type { Report } from "../src/model.ts";
import { merge } from "../src/totals.ts";

function page(count: number): Report {
  return {
    generation: 1, next: null, hours: [], amounts: [], incomplete: false, refresh_ms: null,
    days: [{ date: "2026-12-01", work: 1,
      counts: { done: count, late: 0, latency_ms: 0, missed: 0, paused: 0, skipped: 0, upcoming: 0 } }],
    chores: { more: false, rows: Array.from({ length: count }, (_, index) => ({
      key: { archive: "demo", item: String(index) }, title: "Read", checked: 1, gaps: 0, returns: 0,
      last_gap: null, marks: ["done"],
    })) },
  };
}

test("the visible row budget never truncates the daily totals", () => {
  const report = page(126);
  const tail = page(5);
  tail.refresh_ms = 10;
  merge(report, tail);
  assert.equal(report.chores.rows.length, 128);
  assert.equal(report.chores.more, true);
  assert.equal(report.days[0]?.counts.done, 131);
  assert.equal(report.refresh_ms, 10);
});

test("a changed revision or shifted calendar cannot paint the wrong date", () => {
  const tail = page(1);
  tail.chores.rows[0]?.marks.pop();
  assert.throws(() => merge(page(1), tail), /stale_stream/);
  assert.throws(() => merge(page(1), { ...page(1), generation: 4 }), /stale_stream/);
});
