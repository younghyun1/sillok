// A cursor belongs to the query that produced it. Sparse pages cannot be counted by row count.
export const sizes = [16, 32, 48, 64, 128];
const retained = 1024;
export type Trail<T> = { number: number; previous: (T | null)[] };
export type Turn = "first" | "previous" | "next" | number;

export function firstPage<T>(): Trail<T> {
  return { number: 1, previous: [] };
}

export function advance<T>(trail: Trail<T>, cursor: T | null): Trail<T> {
  return { number: trail.number + 1, previous: [...trail.previous.slice(1 - retained), cursor] };
}

export function back<T>(trail: Trail<T>): Trail<T> {
  return !trail.previous.length ? firstPage() : { number: trail.number - 1, previous: trail.previous.slice(0, -1) };
}

/** A later query or an open editor must retain keyboard focus during delayed reads. */
export function focusList(current: () => boolean, saved?: { scroll: number; focus?: string }): void {
  requestAnimationFrame(() => {
    if (!current() || document.querySelector("dialog[open]")) return;
    const content = document.getElementById("content");
    if (!content) return;
    const row = saved
      ? (saved.focus ? document.getElementById(saved.focus) : null)
      : content.querySelector<HTMLElement>(".row-open, .journal-list button");
    (row ?? content).focus({ preventScroll: true });
    content.scrollTop = saved?.scroll ?? 0;
  });
}
