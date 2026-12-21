import type { Branch, Card, Outline, OutlineNode, Query, Ref } from "./model.ts";

type Entry = Pick<Card, "key" | "parent" | "node">;

/** This matches the Rust projection. Each open branch adds at most eight direct children. */
export const branchLimit = 16;
const levels = Array.from({ length: branchLimit }, (_, i) => i);

/** A bit represents a later sibling on this page. Only the immediate parent draws a junction. */
export function columns(node: OutlineNode, pager = false) {
  return levels.slice(0, node.depth).map(level => {
    const through = (node.continuations & (1 << level)) !== 0;
    const turn = !pager && level + 1 === node.depth;
    return turn ? (through ? "tee" : "elbow") : (through ? "line" : "blank");
  });
}

export const entryId = (key: Ref) => "entry-" + key.archive + "-" + key.item;
const same = (a: Ref, b: Ref) => a.archive === b.archive && a.item === b.item;

export function supportsOutline(query: Query): boolean {
  return (query.pane === "today" || query.pane === "all" || query.pane === "history") && !query.view && !query.parent && !query.only && !query.text;
}

/** Today opens the first few branches once. Explicit collapse sends an empty outline. */
export function initialOutline(pane: Query["pane"]): Outline {
  return pane === "today" ? { expanded: [], preview: true } : { expanded: [] };
}

/** Changing scope never carries disclosures into another page, search, saved group or archive. */
export function firstPage(old: Query, input: Partial<Query>, flat: boolean): Query {
  const query = { ...old, ...input, after: null, number: 1 };
  query.outline = supportsOutline(query) && !flat ? initialOutline(query.pane) : null;
  return query;
}

/** Derive expansion state from the actual rows so stale keys and repaged descendants fall away. */
export function changes(rows: readonly Entry[], key: Ref, number: number | null): Outline | undefined {
  let depth: number | undefined;
  const expanded: Branch[] = [];
  for (const row of rows) {
    const node = row.node;
    if (!node) continue;
    if (same(row.key, key)) {
      depth = node.depth;
      if (number !== null) expanded.push({ key, number });
    } else if (depth === undefined || node.depth <= depth) {
      depth = undefined;
      if (node.page) expanded.push({ key: row.key, number: node.page.number });
    }
  }
  return expanded.length <= branchLimit ? { expanded } : undefined;
}

/** Keyboard movement always resolves against the currently displayed generation. */
export function adjacent(rows: readonly Entry[], card: Entry, right: boolean): Ref | undefined {
  if (right) {
    const i = rows.findIndex(row => same(row.key, card.key));
    const child = rows[i + 1];
    if (i >= 0 && child?.parent === card.key.item && child.key.archive === card.key.archive) return child.key;
  } else if (card.node?.depth) {
    return rows.find(row => row.key.item === card.parent && row.key.archive === card.key.archive)?.key;
  }
  return undefined;
}
