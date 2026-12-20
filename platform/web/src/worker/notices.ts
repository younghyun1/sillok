export type Hint = "ready" | "changed" | "applied" | "reconcile" | "revoked" | "expired";

/** Hints only cause a durable cursor read. A peer-supplied position cannot advance a checkpoint. */
export function notice(raw: string): Hint {
  if (raw.length > 1024) throw new Error("invalid_notice");
  const data: unknown = JSON.parse(raw);
  if (!data || typeof data !== "object" || !("type" in data)) throw new Error("invalid_notice");
  switch (data.type) {
    case "ready": case "changed": case "applied": case "reconcile": case "revoked": case "expired":
      return data.type;
    default: throw new Error("invalid_notice");
  }
}

/** A WebTransport stream has no relationship between chunk and notice boundaries. */
export class Lines {
  #pending = "";
  #decoder = new TextDecoder("utf-8", { fatal: true });

  feed(buffer: Uint8Array, notify: (value: Hint) => void): void {
    if (buffer.byteLength > 64 * 1024) throw new Error("invalid_notice");
    const parts = (this.#pending + this.#decoder.decode(buffer, { stream: true })).split("\n");
    this.#pending = parts.pop() ?? "";
    if (this.#pending.length > 1024) throw new Error("invalid_notice");
    for (const line of parts) notify(notice(line));
  }
}
