import { validId, type Grant } from "./lifetime.ts";
import { removeGrant } from "./worker/database.ts";

// A public record ID, never a password, vault key or bearer credential. Clear it synchronously
// on Lock even when the tab closes before the IndexedDB deletion can finish.
export const pointer = "sillok-unlock-id";

export function current(): string | undefined {
  try {
    const id = localStorage.getItem(pointer);
    if (validId(id)) return id;
  } catch { /* Storage is optional. Never authorize resume without the matching ID. */ }
  return undefined;
}

export function remember(grant: Grant): boolean {
  try {
    localStorage.setItem(pointer, grant.id);
    return current() === grant.id;
  } catch { return false; }
}

/** Always attempt both removals. A stale tab can revoke only its own grant. */
export async function revoke(id = current()): Promise<void> {
  if (!id) return;
  try {
    if (current() === id) localStorage.removeItem(pointer);
  } finally {
    await removeGrant(id);
  }
}
