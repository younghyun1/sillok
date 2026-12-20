import type { Call, Calls, Event, Local } from "./messages.ts";
import type { Change } from "./model.ts";

type Awaiting = { resolve: (value: unknown) => void; reject: (error: Error) => void };

export class Client {
  #worker = new Worker(new URL("./worker/main.ts", import.meta.url), { type: "module", name: "sillok" });
  #next = 0;
  #pending = new Map<number, Awaiting>();
  #active = true;
  update: () => void = () => {};
  status: (value: string) => void = () => {};
  sealed: (reason: string) => void = () => {};

  constructor() {
    this.#worker.onmessage = (event: MessageEvent<Event>) => {
      const item = event.data;
      switch (item.event) {
        case "session": return this.status(item.status);
        case "update": return this.update();
        case "sealed": return this.sealed(item.code);
        case "reply": case "error": {
          const pending = this.#pending.get(item.id);
          this.#pending.delete(item.id);
          if (item.event === "reply") pending?.resolve(item.value);
          else {
            pending?.reject(new Error(item.code));
            if (item.fatal) this.sealed(item.code);
          }
        }
      }
    };
    this.#worker.onerror = () => this.sealed("worker_stopped");
    this.#worker.onmessageerror = () => this.sealed("worker_stopped");
  }

  call<K extends keyof Calls>(kind: K, body: Calls[K][0]): Promise<Calls[K][1]> {
    if (!this.#active) return Promise.reject(new Error("vault_unavailable"));
    if (this.#pending.size >= 24) return Promise.reject(new Error("busy"));
    const id = ++this.#next;
    return new Promise((resolve, reject) => {
      // The call ID binds the Rust-serialized reply to the request type.
      this.#pending.set(id, { resolve: value => resolve(value as Calls[K][1]), reject });
      try {
        this.#worker.postMessage({ id, kind, body } as Call);
      } catch {
        this.#pending.delete(id);
        reject(new Error("invalid_request"));
      }
    });
  }

  async request<K extends keyof Local>(request: K, payload: Local[K][0]): Promise<Local[K][1]> {
    return await this.call("request", { request, payload } as Calls["request"][0]) as Local[K][1];
  }

  change(archive: string, change: Change): Promise<number> {
    return this.request("save", { archive, mutations: [{ id: crypto.randomUUID(), change }] });
  }

  stop(): void {
    this.#active = false;
    this.#worker.terminate();
    for (const pending of this.#pending.values()) pending.reject(new Error("vault_unavailable"));
    this.#pending.clear();
  }
}
