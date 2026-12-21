import type { Browser, Unlock as Opening } from "../wasm/sillok.js";
import { Unlock } from "../wasm/sillok.js";
import { active, hour, hours, Lifetime, validId, type Grant } from "../lifetime.ts";
import * as disk from "./database.ts";

type Record = Grant & { key: CryptoKey; wrapped: string };

/** Never spread a stored record into an IPC response. Only the public times and ID leave the worker. */
function publicGrant(record: Record): Grant {
  return { id: record.id, issued: record.issued, until: record.until };
}

/** Bind the public expiry to a fresh, non-extractable Web Crypto key. The derived wrapping
 * material exists only during this call. WASM separately authenticates the vault profile. */
async function withKey<T>(key: CryptoKey, grant: Grant, action: (material: Uint8Array) => T): Promise<T> {
  const input = new TextEncoder().encode(JSON.stringify([
    "sillok-browser-unlock-v1", location.origin, grant.id, grant.issued, grant.until,
  ]));
  const bytes = new Uint8Array(await crypto.subtle.sign("HMAC", key, input));
  try { return action(bytes); }
  finally { bytes.fill(0); }
}

async function read(db: IDBDatabase, id: string): Promise<Record> {
  if (!validId(id)) throw new Error("unlock_expired");
  const record = await disk.grant(db, id) as Record | undefined;
  if (!record || record.id !== id || !active(record) || typeof record.wrapped !== "string" ||
      record.wrapped.length > 256 || !(record.key instanceof CryptoKey) || record.key.extractable ||
      record.key.type !== "secret" || record.key.algorithm.name !== "HMAC" ||
      record.key.usages.length !== 1 || record.key.usages[0] !== "sign") throw new Error("unlock_expired");
  return record;
}

/** This is only called after an explicit password unlock of an existing writable vault. */
export async function issue(db: IDBDatabase, vault: Browser, duration: number): Promise<Lifetime> {
  if (!hours.some(h => h === duration)) throw new Error("invalid_request");
  const issued = Date.now();
  const grant = { id: crypto.randomUUID(), issued, until: issued + duration * hour };
  const key = await crypto.subtle.generateKey(
    { name: "HMAC", hash: "SHA-256", length: 256 }, false, ["sign"],
  );
  const wrapped = await withKey(key, grant, bytes => vault.remember(bytes));
  const record: Record = { ...grant, key, wrapped };
  await disk.replaceGrant(db, record);
  // Some browsers accept a CryptoKey in put() but cannot deserialize it later.
  await read(db, grant.id);
  return new Lifetime(grant);
}

/** Acquire the writer before reading. Password fallback must never take over another open tab. */
export async function reopen(db: IDBDatabase, id: string, raw: string): Promise<[Opening, Lifetime]> {
  const record = await read(db, id);
  const grant = publicGrant(record);
  const lifetime = new Lifetime(grant);
  const opened = await withKey(record.key, grant, bytes => {
    lifetime.check();
    return Unlock.reopen(raw, bytes, record.wrapped);
  });
  return [opened, lifetime];
}
