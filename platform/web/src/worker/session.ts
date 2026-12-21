import init, { Browser, Unlock } from "../wasm/sillok.js";
import { demo, type Access, type Identify, type Opened, type StateOfStorage } from "../messages.ts";
import type { State } from "../model.ts";
import type { Lifetime } from "../lifetime.ts";
import * as trust from "./trust.ts";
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

/** Never create a vault during automatic resume. Require the current authenticated root,
 * then open the same stream of blocks used for password unlock. */
async function resume(db: IDBDatabase, args: Access): Promise<[Browser, Lifetime?]> {
  const root = await disk.metadata(db);
  if (!("resume" in args)) {
    // A password, import or recovery attempt invalidates any prior automatic unlock.
    await disk.replaceGrant(db);
    if (args.file) {
      if (root) throw new Error("already_exists");
      return [await fromFile(args, args.file, true)];
    }
    if (!root) {
      if (!args.recovery || args.previous) throw new Error("vault_unavailable");
      return [new Browser(args.password, args.recovery)];
    }
    if (args.recovery && !args.previous) throw new Error("already_exists");
  }
  if (!root || parseRoot(root.raw).revision !== root.revision) throw new Error("storage_integrity");
  let unlock: Unlock;
  let lifetime: Lifetime | undefined;
  if ("resume" in args) {
    [unlock, lifetime] = await trust.reopen(db, args.resume, root.raw);
  } else {
    unlock = new Unlock(root.raw, args.password, args.previous, args.recovery);
  }
  try {
    if (unlock.total() !== root.total) throw new Error("storage_integrity");
    for await (const [at, raw] of disk.blocks(db, root.total)) {
      if (at % 32 === 0) lifetime?.check();
      unlock.load(at, raw);
    }
    lifetime?.check();
  } catch (error) {
    unlock.free();
    throw error;
  }
  const vault = unlock.finish(false);
  return lifetime ? [vault, lifetime] : [vault];
}

/** Validate all blocks before importing. Read-only recovery never creates a new browser database. */
async function fromFile(args: Identify, file: Blob, importing = false): Promise<Browser> {
  const parts = records(file);
  const first = await parts.next();
  if (first.done) throw new Error("storage_integrity");
  parseRoot(first.value);
  const unlock = new Unlock(first.value, args.password, "", "");
  let at = 0;
  try {
    for await (const raw of parts) {
      unlock.load(at, raw);
      at++;
    }
  } catch (error) {
    unlock.free();
    throw error;
  }
  // A durable import clears the old session before its first atomic checkpoint.
  return unlock.finish(importing);
}

export class Session {
  #db: IDBDatabase | undefined;
  #release: (() => void) | undefined;
  #vault: Browser | undefined;
  #lifetime: Lifetime | undefined;
  #export = "";
  readonly = false;
  failed = false;

  /** Reject suspended or throttled workers before any new plaintext or network operation. */
  check(): void { this.#lifetime?.check(); }

  get vault(): Browser {
    this.check();
    if (!this.#vault || this.failed) throw new Error("vault_unavailable");
    return this.#vault;
  }

  async unlock(args: Access): Promise<Opened> {
    if (this.#vault || this.failed) throw new Error("already_exists");
    await init();
    try {
      if (demo) {
        this.#vault = Browser.example(Intl.DateTimeFormat().resolvedOptions().timeZone);
      } else if ("readonly" in args && args.readonly && args.file) {
        this.#vault = await fromFile(args, args.file);
        this.readonly = true;
      } else {
        this.#release = await acquire();
        this.#db = await disk.connect();
        [this.#vault, this.#lifetime] = await resume(this.#db, args);
      }
      await this.checkpoint();
      const response = JSON.parse(this.vault.dispatch("request", '{"request":"state"}')) as { payload: State };
      const opened: Opened = { state: response.payload, readonly: this.readonly };
      if (this.#db && "hours" in args && args.hours && !args.recovery && !args.previous && !args.file && !args.readonly) {
        try { this.#lifetime = await trust.issue(this.#db, this.vault, args.hours); }
        catch {
          // A missing CryptoKey store must never strand a password-unlocked vault.
          await disk.replaceGrant(this.#db);
          opened.unavailable = true;
        }
      }
      this.check();
      if (this.#lifetime) opened.grant = this.#lifetime.grant;
      return opened;
    } catch (error) {
      this.close();
      throw error;
    }
  }

  /** Delete before account changes reach a durable checkpoint. Never renew the deadline. */
  async revoke(): Promise<void> {
    if (this.#lifetime && this.#db) await disk.replaceGrant(this.#db);
  }

  /** No network step or mutation can be acknowledged until its delta is durable. */
  async checkpoint(): Promise<void> {
    if (!this.#db) return;
    try {
      const delta = this.vault.stage();
      if (delta === undefined) return;
      const change = JSON.parse(delta) as Delta;
      await disk.publish(this.#db, change, slot => this.vault.packet(slot));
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
    this.#lifetime = undefined;
    this.#db?.close();
    this.#db = undefined;
    this.#release?.();
    this.#release = undefined;
    this.#export = "";
  }
}
