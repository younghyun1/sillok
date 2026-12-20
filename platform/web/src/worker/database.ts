import { limit, signature, type Delta } from "./files.ts";

const dbName = "sillok-browser";
const storeName = "vault";
const rootKey = "root";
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

export async function metadata(db: IDBDatabase): Promise<RootRecord | undefined> {
  const root: unknown = await read(db.transaction(storeName).objectStore(storeName).get(rootKey));
  if (root === undefined) return;
  const record = root as RootRecord;
  if (!record || typeof record.raw !== "string" || !Number.isInteger(record.total) ||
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
      if (typeof value !== "string" || value.length > 24576) throw new Error("storage_integrity");
      yield [at + index, value];
    }
  }
}

/** The previous root, changed encrypted blocks and new root form one compare-and-set transaction. */
export async function publish(db: IDBDatabase, delta: Delta): Promise<void> {
  if (delta.total < 1 || delta.total > limit || delta.blocks.length > delta.total)
    throw new Error("limit_exceeded");
  const tx = db.transaction(storeName, "readwrite", { durability: "strict" });
  const done = completed(tx);
  const store = tx.objectStore(storeName);
  const request = store.get(rootKey);
  request.onsuccess = () => {
    try {
      const previous = request.result as RootRecord | undefined;
      if ((previous === undefined ? null : previous.revision) !== delta.base) {
        tx.abort();
        return;
      }
      if (previous && previous.total > delta.total) store.delete(IDBKeyRange.bound(delta.total, limit));
      for (const [position, data] of delta.blocks) store.put(JSON.stringify(data), position);
      store.put({
        raw: JSON.stringify(delta.root), total: delta.total, revision: delta.root.revision,
      } satisfies RootRecord, rootKey);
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
  for await (const [, raw] of blocks(db, root.total)) data.push(raw, "\n");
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
