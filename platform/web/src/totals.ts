import type { Report, Summary } from "./model.ts";

export function add(target: Summary, other: Summary): void {
  for (const field of ["done", "missed", "skipped", "paused", "upcoming", "late", "latency_ms"] as const) {
    const next = target[field] + other[field];
    if (!Number.isSafeInteger(next)) throw new Error("limit_exceeded");
    target[field] = next;
  }
}

/** Merge only stable, matching windows. Rates are computed after all pages have contributed. */
export function merge(target: Report, next: Report): void {
  if (target.generation !== next.generation || target.days.length !== next.days.length ||
    target.hours.length !== next.hours.length) throw new Error("stale_stream");
  for (const [i, day] of next.days.entries()) {
    const slot = target.days[i];
    if (!slot || slot.date !== day.date) throw new Error("stale_stream");
    add(slot.counts, day.counts);
    slot.work += day.work;
  }
  for (const [i, hour] of next.hours.entries()) {
    const slot = target.hours[i];
    if (slot) add(slot, hour);
  }
  for (const amount of next.amounts) {
    const prior = target.amounts.find(a => a.unit === amount.unit && a.scale === amount.scale);
    if (prior) prior.amount += amount.amount;
    else if (target.amounts.length < 512) target.amounts.push(amount);
    else target.incomplete = true;
  }
  target.incomplete ||= next.incomplete;
  const room = Math.max(0, 128 - target.chores.rows.length);
  target.chores.more ||= next.chores.more || next.chores.rows.length > room;
  for (const row of next.chores.rows.slice(0, room)) {
    if (row.marks.length !== target.days.length) throw new Error("stale_stream");
    target.chores.rows.push(row);
  }
  target.next = next.next;
  if (next.refresh_ms !== null) target.refresh_ms = Math.min(target.refresh_ms ?? Infinity, next.refresh_ms);
}

export function status(value: Summary): string {
  if (value.done && (value.missed || value.upcoming)) return "Partial";
  if (value.done) return "Complete";
  if (value.missed) return "Missed";
  if (value.upcoming) return "Upcoming";
  if (value.skipped) return "Skipped";
  if (value.paused) return "Paused";
  return "Empty";
}

export function describe(value: Summary): string {
  return status(value) + " · " + value.done + " done, " + value.missed + " missed, " + value.skipped +
    " skipped, " + value.late + " late, " + value.paused + " paused, " + value.upcoming + " ahead";
}

export function summary(report: Report): Summary {
  const total = { done: 0, missed: 0, skipped: 0, paused: 0, upcoming: 0, late: 0, latency_ms: 0 };
  for (const day of report.days) add(total, day.counts);
  return total;
}

/** All user-entered labels are excluded from the plaintext spreadsheet export. */
export function csv(report: Report): string {
  const lines = ["date,done,missed,skipped,paused,upcoming,late,latency_ms,work_events"];
  for (const { date, counts: c, work } of report.days)
    lines.push([date, c.done, c.missed, c.skipped, c.paused, c.upcoming, c.late, c.latency_ms, work].join(","));
  return lines.join("\r\n") + "\r\n";
}
