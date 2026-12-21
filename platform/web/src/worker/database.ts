import { limit, packetBytes, rootBytes, signature, type Delta } from "./files.ts";

const dbName = "sillok-browser";
const storeName = "vault";
const rootKey = "root";
const prefix = "unlock/";
export type RootRecord = { raw: string; total: number; revision: string };

function completed(tx: IDBTransaction): Promise<void> {
  return new Promise((resolve, reject) => {
    tx.oncomplete = () => resolve();
    tx.onabort = () => reject(new Error(tx.error?.name === "QuotaExceededError" ? "quota" : "save_failed"));
  });
}

function read<T>(request: IDBRequest<T>): Promise<T> {
  return new Promise((resolve, reject) => {
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(new Error("storage_integrity"));
  });
}

export function connect(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const request = indexedDB.open(dbName, 1);
    let blocked = false;
    request.onupgradeneeded = () => request.result.createObjectStore(storeName);
    request.onerror = () => reject(new Error("no_storage"));
    request.onblocked = () => { blocked = true; reject(new Error("other_tab")); };
    request.onsuccess = () => {
      const db = request.result;
      db.onversionchange = () => db.close();
      if (blocked) db.close();
      else resolve(db);
    };
  });
}

/** The temporary key is outside both the numeric block range and the portable export. */
export function grant(db: IDBDatabase, id: string): Promise<unknown> {
  return read(db.transaction(storeName).objectStore(storeName).get(prefix + id));
}

/** Replace all previous grants atomically. Never modify an encrypted root or block here. */
export async function replaceGrant(db: IDBDatabase, entry?: { id: string }): Promise<void> {
  const tx = db.transaction(storeName, "readwrite", { durability: "strict" });
  const done = completed(tx);
  const store = tx.objectStore(storeName);
  try {
    store.delete(IDBKeyRange.bound(prefix, prefix + "\uffff"));
    if (entry) store.put(entry, prefix + entry.id);
  } catch {
    tx.abort();
  }
  await done;
}

/** Remove exactly the old session. A delayed lock cannot delete a later password unlock. */
export async function removeGrant(id: string): Promise<void> {
  const db = await connect();
  try {
    const tx = db.transaction(storeName, "readwrite", { durability: "strict" });
    const done = completed(tx);
    tx.objectStore(storeName).delete(prefix + id);
    await done;
  } finally { db.close(); }
}

export async function metadata(db: IDBDatabase): Promise<RootRecord | undefined> {
  const root: unknown = await read(db.transaction(storeName).objectStore(storeName).get(rootKey));
  if (root === undefined) return;
  const record = root as RootRecord;
  if (!record || typeof record.raw !== "string" || record.raw.length > rootBytes || !Number.isInteger(record.total) ||
      record.total < 1 || record.total > limit || typeof record.revision !== "string")
    throw new Error("storage_integrity");
  return record;
}

/** Read at most 32 encrypted blocks in one transaction. Never cache the decrypted database in JS. */
export async function* blocks(db: IDBDatabase, total: number): AsyncGenerator<[number, string]> {
  for (let at = 0; at < total; at += 32) {
    const end = Math.min(at + 32, total);
    const store = db.transaction(storeName).objectStore(storeName);
    const chunk: unknown[] = await read(store.getAll(IDBKeyRange.bound(at, end - 1), 32));
    if (chunk.length !== end - at) throw new Error("storage_integrity");
    for (const [index, value] of chunk.entries()) {
      if (typeof value !== "string" || value.length > packetBytes) throw new Error("storage_integrity");
      yield [at + index, value];
    }
  }
}

/** The previous root, changed encrypted blocks and new root form one compare-and-set transaction. */
export async function publish(db: IDBDatabase, delta: Delta, seal: (slot: number) => string): Promise<void> {
  if (!Number.isInteger(delta.total) || delta.total < 1 || delta.total > limit || delta.blocks.length > delta.total)
    throw new Error("limit_exceeded");
  const raw = JSON.stringify(delta.root);
  if (raw.length > rootBytes) throw new Error("limit_exceeded");
  let previousSlot = -1;
  for (const slot of delta.blocks) {
    if (!Number.isInteger(slot) || slot <= previousSlot || slot >= delta.total) throw new Error("storage_integrity");
    previousSlot = slot;
  }
  const tx = db.transaction(storeName, "readwrite", { durability: "strict" });
  const done = completed(tx);
  const store = tx.objectStore(storeName);
  const request = store.get(rootKey);
  // IDB requests keep the transaction alive. Only one small batch of strings is queued at a time,
  // even when recovery replaces every block. A failed batch rolls back the entire checkpoint.
  let next = 0;
  function batch(): void {
    try {
      const end = Math.min(next + 32, delta.blocks.length);
      while (next < end) {
        const slot = delta.blocks[next++];
        if (slot === undefined) throw new Error("storage_integrity");
        const data = seal(slot);
        if (data.length > packetBytes) throw new Error("limit_exceeded");
        const write = store.put(data, slot);
        if (next === end && next < delta.blocks.length) {
          write.onsuccess = batch;
          return;
        }
      }
      store.put({ raw, total: delta.total, revision: delta.root.revision } satisfies RootRecord, rootKey);
    } catch {
      tx.abort();
    }
  }
  request.onsuccess = () => {
    try {
      const previous = request.result as RootRecord | undefined;
      if ((previous === undefined ? null : previous.revision) !== delta.base) {
        tx.abort();
        return;
      }
      if (previous && previous.total > delta.total) store.delete(IDBKeyRange.bound(delta.total, limit));
      batch();
    } catch {
      tx.abort();
    }
  };
  await done;
}

export async function backup(db: IDBDatabase): Promise<{ blob: Blob; revision: string }> {
  const root = await metadata(db);
  if (!root) throw new Error("storage_integrity");
  const data: BlobPart[] = [signature, "\n", root.raw, "\n"];
  const group: string[] = [];
  for await (const [, raw] of blocks(db, root.total)) {
    group.push(raw, "\n");
    if (group.length === 64) {
      data.push(new Blob(group));
      group.length = 0;
    }
  }
  data.push(...group);
  return { blob: new Blob(data, { type: "application/octet-stream" }), revision: root.revision };
}

/** Deletion requires the current export revision. A concurrent edit invalidates the confirmation. */
export async function erase(db: IDBDatabase, revision: string): Promise<void> {
  const tx = db.transaction(storeName, "readwrite", { durability: "strict" });
  const done = completed(tx);
  const store = tx.objectStore(storeName);
  const check = store.get(rootKey);
  check.onsuccess = () => {
    if (!revision || (check.result as RootRecord | undefined)?.revision !== revision) tx.abort();
    else store.clear();
  };
  await done;
}
