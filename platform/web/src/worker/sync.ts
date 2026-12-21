import { demo, type Callback, type Download, type Event } from "../messages.ts";
import type { Control, Result } from "../model.ts";
import { request, type Command } from "./http.ts";
import { listen } from "./live.ts";
import type { Hint } from "./notices.ts";
import { Serial } from "./serial.ts";
import type { Session } from "./session.ts";

type Step = (Command & { progress?: Download }) | { value: Result; more: boolean };
type Send = (event: Event) => void;
type Trigger = "control" | "begin" | "exchange";
type Mode = "sync" | "catch_up";

export class Sync {
  #session: Session;
  #writer: Serial;
  #jobs = new Serial(6);
  #send: Send;
  #feed: AbortController | undefined;
  #refresh: number | undefined;
  #retry: number | undefined;
  #wake: number | undefined;
  #round = false;
  #downloading = false;
  #ready = false;
  #pending: Mode | undefined;
  #delay = 500;
  #visible = false;
  #paused = false;

  constructor(session: Session, writer: Serial, send: Send) {
    this.#session = session;
    this.#writer = writer;
    this.#send = send;
  }

  #status(status: string): void {
    this.#send({ event: "session", status });
  }

  #allowed(): boolean {
    return !demo && !this.#session.readonly && !this.#session.failed;
  }

  #online(): boolean {
    return this.#allowed() && !this.#paused && this.#visible;
  }

  #disconnect(): void {
    this.#clearProgress();
    this.#feed?.abort();
    this.#feed = undefined;
    this.#ready = false;
    clearTimeout(this.#refresh);
    clearTimeout(this.#retry);
    clearTimeout(this.#wake);
    this.#retry = undefined;
    this.#wake = undefined;
  }

  foreground(visible: boolean): void {
    this.#visible = visible;
    this.#disconnect();
    if (!visible || !this.#allowed()) return;
    this.#paused = false;
    this.wake(true);
  }

  #failed(error: unknown): void {
    const reason = error instanceof Error ? error.message : "";
    if (this.#session.failed) {
      this.#send({ event: "sealed", code: reason === "quota" ? "quota" : "save_failed" });
      return;
    }
    if (!this.#online()) return;
    if (reason === "sign_in_required" || reason === "unsupported_transport") {
      this.#paused = true;
      this.#disconnect();
      this.#status(reason);
      return;
    }
    this.#status("offline");
    if (this.#retry !== undefined) return;
    this.#retry = setTimeout(() => {
      this.#retry = undefined;
      this.wake(true);
    }, this.#delay * (0.8 + Math.random() * 0.4));
    this.#delay = Math.min(60_000, this.#delay * 2);
  }

  /** Retry only on loss, expiry or an actual invalidation. No interval polls a healthy service. */
  #listen(expires: number, quic: boolean): void {
    if (!this.#online() || this.#feed) return;
    const live = new AbortController();
    this.#feed = live;
    this.#refresh = setTimeout(() => {
      if (!live.signal.aborted) this.foreground(true);
    }, Math.max(1000, expires - Date.now() - 45_000));
    const receive = (hint: Hint, channel: "sse" | "quic") => {
      if (live.signal.aborted) return;
      switch (hint) {
        case "ready":
          this.#delay = 500;
          this.#ready = true;
          this.#status(channel);
          this.wake(true);
          break;
        case "reconcile":
          this.foreground(true);
          break;
        case "expired": case "revoked":
          this.#failed(new Error("sign_in_required"));
          break;
        case "applied": this.wake(true, 150); break;
        case "changed": this.wake(false); break;
      }
    };
    void listen(quic, live.signal, receive).catch((error: unknown) => {
      if (this.#feed !== live) return;
      this.#disconnect();
      this.#failed(error);
    });
  }

  /** Never hold the writer while fetching data, even on slow internet. */
  async #drive(action: string, body: unknown): Promise<{ value: Result; more: boolean }> {
    const step = (kind: string, raw: string) => this.#writer.run(async () => {
      try {
        return JSON.parse(this.#session.vault.network(kind, raw, location.origin)) as Step;
      } finally {
        await this.#session.checkpoint();
      }
    });
    try {
      let next = await step(action, JSON.stringify(body ?? null));
      while ("path" in next) {
        if (next.progress) {
          this.#downloading = true;
          this.#send({ event: "progress", value: next.progress });
        }
        next = await step("reply", await request(next));
      }
      if (!next.more && this.#downloading && action === "control" && body && typeof body === "object" &&
          "action" in body && (body.action === "sync" || body.action === "catch_up")) this.#clearProgress();
      return next;
    } catch (error) {
      this.#clearProgress();
      if (!this.#session.failed) await step("cancel", "");
      throw error;
    }
  }

  #clearProgress(): void {
    if (this.#downloading) this.#send({ event: "progress", value: null });
    this.#downloading = false;
  }

  async #credentials(): Promise<[number, boolean] | null> {
    const current = await this.#writer.run(async () =>
      JSON.parse(this.#session.vault.dispatch("status", "")) as [string, boolean] | null);
    if (!current) return null;
    return [Date.parse(current[0]), current[1]];
  }

  async #prepare(): Promise<boolean> {
    let status = await this.#credentials();
    if (!status) {
      this.#status("local");
      return false;
    }
    if (status[0] <= Date.now() + 60_000) {
      this.#disconnect();
      await this.#drive("renew", null);
      status = await this.#credentials();
      if (!status || status[0] <= Date.now() + 60_000) throw new Error("sign_in_required");
    }
    this.#listen(...status);
    return true;
  }

  /** Explicit controls never replay automatically after a lost response. */
  async command(kind: Trigger, body: Control | Callback | string | null | undefined): Promise<Result> {
    if (!this.#allowed()) throw new Error("offline_only");
    return this.#jobs.run(async () => {
      if (kind === "control" && !await this.#prepare()) throw new Error("sign_in_required");
      const exit = body && typeof body === "object" && "action" in body && body.action === "sign_out";
      if (exit) {
        this.#disconnect();
        await this.#session.revoke();
      }
      const { value, more } = await this.#drive(kind, body);
      if (kind === "exchange" || exit) this.foreground(true);
      if (more) this.wake(true);
      this.#send({ event: "update" });
      return value;
    });
  }

  /** Coalesce bursts into one subsequent round. Backlog drains a page per archive per round. */
  wake(receipts: boolean, delay = 0): void {
    if (!this.#online()) return;
    this.#pending = receipts || this.#pending === "catch_up" ? "catch_up" : "sync";
    if (this.#round || this.#retry !== undefined) return;
    if (this.#wake !== undefined) {
      if (delay > 0) return;
      clearTimeout(this.#wake);
    }
    this.#wake = setTimeout(() => {
      this.#wake = undefined;
      this.#round = true;
      void this.#jobs.run(async () => {
        if (!this.#online() || !this.#pending) return;
        const action = this.#pending;
        this.#pending = undefined;
        if (!await this.#prepare() || !this.#ready) return;
        const { more } = await this.#drive("control", { action });
        this.#send({ event: "update" });
        if (more) this.wake(false);
      }).catch((error: unknown) => this.#failed(error)).finally(() => {
        this.#round = false;
        if (this.#pending) this.wake(false);
      });
    }, delay);
  }
}
