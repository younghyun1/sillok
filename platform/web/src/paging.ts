// Numbers refer to the current filter and its visible results, independent of the underlying cursor.
export const sizes = [16, 32, 48, 64, 128];
export type Turn = "first" | "previous" | "next" | number;

/** Keep the same number of targets on both ends of a list. No array scales with the result size. */
export function pageWindow(current: number, pages: number, slots: number): number[] {
  const width = Math.min(Math.max(1, pages), Math.max(1, Math.min(7, slots)));
  const first = Math.max(1, Math.min(current - Math.floor(width / 2), pages - width + 1));
  return Array.from({ length: width }, (_, at) => at + first);
}

/** Keep the first visible row at its old offset when sync inserts items above it. */
export function retainRow(): () => void {
  const main = document.getElementById("content");
  if (!main || main.scrollTop < 1) return () => {};
  const previous = main.scrollTop;
  const top = main.querySelector(".toolbar")?.getBoundingClientRect().bottom ?? main.getBoundingClientRect().top;
  const anchors: { id: string; y: number }[] = [];
  for (const row of main.querySelectorAll<HTMLElement>(".row-open[id], .journal-list button[id]")) {
    const box = row.getBoundingClientRect();
    if (box.bottom > top) anchors.push({ id: row.id, y: box.top });
    if (anchors.length === 3) break;
  }
  return () => {
    if (main.scrollTop !== previous || !main.isConnected) return;
    for (const entry of anchors) {
      const row = document.getElementById(entry.id);
      if (row) {
        main.scrollTop += row.getBoundingClientRect().top - entry.y;
        break;
      }
    }
  };
}

/** A later query or an open editor must retain keyboard focus during delayed reads. */
export function focusList(current: () => boolean, origin: Element | null, saved?: { scroll: number; focus?: string }): void {
  requestAnimationFrame(() => {
    if (!current() || document.querySelector("dialog[open]")) return;
    // A click or keystroke can move focus between the read and the next frame.
    if (document.activeElement !== origin && document.activeElement !== document.body) return;
    const content = document.getElementById("content");
    if (!content) return;
    const row = saved
      ? (saved.focus ? document.getElementById(saved.focus) : null)
      : content.querySelector<HTMLElement>(".row-open, .journal-list button");
    (row ?? content).focus({ preventScroll: true });
    content.scrollTop = saved?.scroll ?? 0;
  });
}
