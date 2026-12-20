import init, { Browser, Unlock } from "../wasm/sillok.js";
import { demo, type Identify, type StateOfStorage } from "../messages.ts";
import type { State } from "../model.ts";
import * as disk from "./database.ts";
import { parseRoot, records, type Delta } from "./files.ts";

/** Acquire an exclusive Web Lock for the unlocked lifetime, including blocked IDB writes. */
async function acquire(): Promise<() => void> {
  if (!navigator.locks) throw new Error("no_storage");
  const lease = Promise.withResolvers<() => void>();
  const lifetime = Promise.withResolvers<void>();
  void navigator.locks.request("sillok-writer", { ifAvailable: true }, lock => {
    if (!lock) {
      lease.reject(new Error("other_tab"));
      return;
    }
    lease.resolve(lifetime.resolve);
    return lifetime.promise;
  }).catch(() => lease.reject(new Error("no_storage")));
  return lease.promise;
}

export async function inspect(): Promise<StateOfStorage> {
  if (demo) return { exists: false, durable: false };
  if (!navigator.locks || !globalThis.indexedDB) return { exists: false, durable: false };
  try {
    const db = await disk.connect();
    try {
      return { exists: Boolean(await disk.metadata(db)), durable: true };
    } finally {
      db.close();
    }
  } catch (error) {
    if (error instanceof Error && error.message === "no_storage") return { exists: false, durable: false };
    throw error;
  }
}

async function resume(db: IDBDatabase, args: Identify): Promise<Browser> {
  const root = await disk.metadata(db);
  if (args.file) {
    if (root) throw new Error("already_exists");
    return fromFile(args, args.file, db);
  }
  if (!root) {
    if (!args.recovery || args.previous) throw new Error("vault_unavailable");
    return new Browser(args.password, args.recovery);
  }
  if (args.recovery && !args.previous) throw new Error("already_exists");
  if (parseRoot(root.raw).revision !== root.revision) throw new Error("storage_integrity");
  const unlock = new Unlock(root.raw, args.password, args.previous, args.recovery);
  try {
    if (unlock.total() !== root.total) throw new Error("storage_integrity");
    for await (const [at, raw] of disk.blocks(db, root.total)) unlock.load(at, raw);
  } catch (error) {
    unlock.free();
    throw error;
  }
  return unlock.finish();
}

/** Validate all blocks before importing. Read-only recovery never creates a new browser database. */
async function fromFile(args: Identify, file: Blob, db?: IDBDatabase): Promise<Browser> {
  const parts = records(file);
  const first = await parts.next();
  if (first.done) throw new Error("storage_integrity");
  const root = parseRoot(first.value);
  const unlock = new Unlock(first.value, args.password, "", "");
  const blocks: Delta["blocks"] = [];
  let at = 0;
  try {
    for await (const raw of parts) {
      unlock.load(at, raw);
      if (db) blocks.push([at, JSON.parse(raw) as unknown]);
      at++;
    }
  } catch (error) {
    unlock.free();
    throw error;
  }
  const vault = unlock.finish();
  if (db) {
    try {
      await disk.publish(db, { base: null, root, total: at, blocks });
      vault.dispatch("forget", "");
    } catch (error) {
      vault.free();
      throw error;
    }
  }
  return vault;
}

export class Session {
  #db: IDBDatabase | undefined;
  #release: (() => void) | undefined;
  #vault: Browser | undefined;
  #export = "";
  readonly = false;
  failed = false;

  get vault(): Browser {
    if (!this.#vault || this.failed) throw new Error("vault_unavailable");
    return this.#vault;
  }

  async unlock(args: Identify): Promise<State> {
    if (this.#vault || this.failed) throw new Error("already_exists");
    await init();
    try {
      if (demo) {
        this.#vault = Browser.example(Intl.DateTimeFormat().resolvedOptions().timeZone);
      } else if (args.readonly && args.file) {
        this.#vault = await fromFile(args, args.file);
        this.readonly = true;
      } else {
        this.#release = await acquire();
        this.#db = await disk.connect();
        this.#vault = await resume(this.#db, args);
      }
      await this.checkpoint();
      const response = JSON.parse(this.vault.dispatch("request", '{"request":"state"}')) as { payload: State };
      return response.payload;
    } catch (error) {
      this.close();
      throw error;
    }
  }

  /** No network step or mutation can be acknowledged until its delta is durable. */
  async checkpoint(): Promise<void> {
    if (!this.#db) return;
    try {
      const delta = this.vault.stage();
      if (delta === undefined) return;
      const change = JSON.parse(delta) as Delta;
      await disk.publish(this.#db, change);
      this.vault.published(change.root.revision);
    } catch (error) {
      this.failed = true;
      this.close();
      throw error;
    }
  }

  async backup(): Promise<Blob> {
    if (!this.#db || !this.#vault) throw new Error("vault_unavailable");
    const { blob, revision } = await disk.backup(this.#db);
    this.#export = revision;
    return blob;
  }

  async erase(text: string): Promise<void> {
    if (!this.#db || text !== "ERASE" || !this.#export) throw new Error("backup_required");
    await disk.erase(this.#db, this.#export);
    this.close();
  }

  close(): void {
    this.#vault?.free();
    this.#vault = undefined;
    this.#db?.close();
    this.#db = undefined;
    this.#release?.();
    this.#release = undefined;
    this.#export = "";
  }
}
