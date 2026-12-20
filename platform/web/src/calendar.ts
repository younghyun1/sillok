import type { Query, Summary } from "./model.ts";

export const zone = () => Intl.DateTimeFormat().resolvedOptions().timeZone;
const two = (value: number) => String(value).padStart(2, "0");
export const civil = (date: Date) => date.getFullYear() + "-" + two(date.getMonth() + 1) + "-" + two(date.getDate());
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

export function startDay(): number {
  const locale = new Intl.Locale(Intl.DateTimeFormat().resolvedOptions().locale);
  if ("getWeekInfo" in locale && typeof locale.getWeekInfo === "function")
    return (locale.getWeekInfo() as { firstDay: number }).firstDay % 7;
  return locale.region === "US" ? 0 : 1;
}

export function initial(): Query {
  return { pane: "today", date: today(), zone: zone(), archive: null, text: "", category: null,
    view: null, parent: null, after: null, limit: 64 };
}

export function rate(summary: Pick<Summary, "done" | "missed">): string {
  const total = summary.done + summary.missed;
  return total ? Math.round(100 * summary.done / total) + "%" : "No opportunities";
}
