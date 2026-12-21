import type { Query, Summary } from "./model.ts";

export const zone = () => Intl.DateTimeFormat().resolvedOptions().timeZone;
const two = (value: number) => String(value).padStart(2, "0");
export const civil = (date: Date) => String(date.getFullYear()).padStart(4, "0") + "-" + two(date.getMonth() + 1) + "-" + two(date.getDate());
export const dateOf = (value: string) => new Date(value + "T12:00:00");
export const today = () => civil(new Date());
export const nowTime = (date = new Date()) => two(date.getHours()) + ":" + two(date.getMinutes());
export const weekday = (date: string, format: "long" | "short" = "short") =>
  dateOf(date).toLocaleDateString(undefined, { weekday: format });
export const displayDay = (date: string) => dateOf(date).toLocaleDateString(undefined, { day: "numeric", month: "short" });
export const displayClock = (value: number | string) =>
  new Date(value).toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" });

export function shift(value: string, days: number): string {
  const at = dateOf(value);
  at.setDate(at.getDate() + days);
  return civil(at);
}

export function week(value: string, start: number): string[] {
  const day = dateOf(value).getDay();
  return Array.from({ length: 7 }, (_, i) => shift(value, i - (day - start + 7) % 7));
}

// Display weeks in the same order as the schedule's seven weekday bits.
export const startDay = () => 1;
export const weekdays = Array.from({ length: 7 }, (_, i) => weekday("2024-01-0" + (i + 1)));
export const monthTitle = (date: string) => dateOf(date).toLocaleDateString(undefined, { month: "long", year: "numeric" });
export const offset = (date: string) => (dateOf(date).getDay() + 7 - startDay()) % 7;

/** Move across calendar months, clamping January 31 to the last day of February. */
export function moveMonth(value: string, delta: number): string {
  const day = dateOf(value);
  const target = new Date(day);
  target.setDate(1);
  target.setMonth(target.getMonth() + delta + 1);
  target.setDate(0);
  target.setDate(Math.min(day.getDate(), target.getDate()));
  return target.getFullYear() >= 1 && target.getFullYear() <= 9999 ? civil(target) : value;
}

/** Civil dates advance by columns, with Monday in column zero. */
export function monthDays(value: string): string[] {
  const first = value.slice(0, 8) + "01";
  const final = dateOf(first);
  final.setMonth(final.getMonth() + 1);
  final.setDate(0);
  return Array.from({ length: final.getDate() }, (_, day) => first.slice(0, 8) + two(day + 1));
}

/** Keep the original array indices so check-in marks stay paired with civil dates. */
export function splitMonths(days: { date: string }[]) {
  const months: { first: string; offset: number; slots: number[] }[] = [];
  for (const [index, day] of days.entries()) {
    const prior = months.at(-1);
    if (prior && prior.first.slice(0, 7) === day.date.slice(0, 7)) prior.slots.push(index);
    else months.push({ first: day.date, offset: offset(day.date), slots: [index] });
  }
  return months;
}

export function initial(): Query {
  return { pane: "today", date: today(), zone: zone(), archive: null, text: "", category: null,
    view: null, parent: null, after: null, limit: 64 };
}

export function rate(summary: Pick<Summary, "done" | "missed">): string {
  const total = summary.done + summary.missed;
  return total ? Math.round(100 * summary.done / total) + "%" : "No opportunities";
}
