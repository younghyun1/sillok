import { strict as assert } from "node:assert";
import { test } from "node:test";
import { monthDays, moveMonth, offset, shift, splitMonths, startDay, week } from "../src/calendar.ts";
import { pageWindow } from "../src/paging.ts";

test("numbered pages keep a fixed button count at both ends and the current page in view", () => {
  assert.deepEqual(pageWindow(1, 921, 5), [1, 2, 3, 4, 5]);
  assert.deepEqual(pageWindow(920, 921, 5), [917, 918, 919, 920, 921]);
  assert.deepEqual(pageWindow(100, 921, 3), [99, 100, 101]);
  assert.deepEqual(pageWindow(2, 2, 5), [1, 2]);
  assert.deepEqual(pageWindow(1, 0, 3), [1]);
  assert.equal(pageWindow(14_729, 100_000_000, 999).length, 7);
});

test("Monday starts the week, including weeks that cross years and daylight transitions", () => {
  assert.equal(startDay(), 1);
  assert.deepEqual(week("2027-01-03", startDay()), [
    "2026-12-28", "2026-12-29", "2026-12-30", "2026-12-31", "2027-01-01", "2027-01-02", "2027-01-03",
  ]);
  assert.equal(shift("2026-03-08", 1), "2026-03-09");
  assert.equal(shift("2026-11-01", 1), "2026-11-02");
  assert.equal(offset("2026-12-28"), 0);
  assert.equal(offset("2027-01-03"), 6);
});

test("month navigation clamps dates and never shifts a check-in to another month", () => {
  assert.equal(moveMonth("2028-01-31", 1), "2028-02-29");
  assert.equal(moveMonth("2028-02-29", -12), "2027-02-28");
  assert.equal(moveMonth("2026-12-30", 1), "2027-01-30");
  assert.equal(moveMonth("0001-01-01", -1), "0001-01-01");
  assert.equal(moveMonth("9999-12-31", 1), "9999-12-31");
  assert.equal(monthDays("2000-02-01").at(-1), "2000-02-29");
  assert.equal(monthDays("2100-02-03").length, 28);
  assert.equal(monthDays("2027-01-01").length, 31);
  const days = Array.from({ length: 6 }, (_, i) => ({ date: shift("2026-12-29", i) }));
  assert.deepEqual(splitMonths(days), [
    { first: "2026-12-29", offset: 1, slots: [0, 1, 2] },
    { first: "2027-01-01", offset: 4, slots: [3, 4, 5] },
  ]);
});
