import { request } from "./http.ts";
import { Lines, notice, type Hint } from "./notices.ts";

type Notify = (hint: Hint) => void;

/** EventSource can share the browser HTTP/2 connection with GET and POST. Own the retry policy. */
function events(signal: AbortSignal, notify: Notify): Promise<void> {
  return new Promise((resolve, reject) => {
    const source = new EventSource("/v2/events");
    const close = () => { source.close(); resolve(); };
    const fail = () => { source.close(); reject(new Error("disconnected")); };
    source.onerror = fail;
    source.onmessage = event => {
      try {
        if (typeof event.data !== "string") return fail();
        notify(notice(event.data));
      } catch {
        fail();
      }
    };
    signal.addEventListener("abort", close, { once: true });
    if (signal.aborted) close();
  });
}

/** The single-use ticket travels inside the encrypted stream. Browser TLS selection remains opaque. */
async function transport(signal: AbortSignal, notify: Notify): Promise<void> {
  if (!globalThis.WebTransport) throw new Error("unsupported_transport");
  const ticket: unknown = JSON.parse(await request({
    path: "events/ticket", method: "POST", body: "null", limit: 2048,
  }, signal));
  signal.throwIfAborted();
  if (typeof ticket !== "string" || !/^[A-Za-z0-9_-]{43}$/.test(ticket)) throw new Error("invalid_notice");
  const client = new WebTransport(location.origin + "/v2/events/quic");
  const close = () => client.close();
  signal.addEventListener("abort", close, { once: true });
  void client.closed.catch(() => undefined);
  try {
    await client.ready;
    const stream = await client.createBidirectionalStream();
    const writer = stream.writable.getWriter();
    await writer.write(new TextEncoder().encode(ticket));
    await writer.close();
    const reader = stream.readable.getReader();
    const lines = new Lines();
    while (!signal.aborted) {
      const { value, done } = await reader.read();
      if (done) break;
      lines.feed(value, notify);
    }
  } finally {
    signal.removeEventListener("abort", close);
    close();
  }
}

type Ready = (hint: Hint, channel: "sse" | "quic") => void;

/** One subscription at a time. A failed authenticated feed requires reconciliation.
 * Only a missing implementation or blocked UDP path permits a same-origin channel change.
 */
export async function listen(quic: boolean, signal: AbortSignal, callback: Ready): Promise<void> {
  const order = quic ? ["quic", "sse"] as const : ["sse"] as const;
  for (const channel of order) {
    if (signal.aborted) return;
    const handshake = new AbortController();
    const lifetime = AbortSignal.any([signal, handshake.signal]);
    let ready = false;
    const deadline = setTimeout(() => handshake.abort(), channel === "quic" ? 2500 : 15_000);
    const receive = (hint: Hint) => {
      if (lifetime.aborted) return;
      if (ready === (hint === "ready")) throw new Error("invalid_notice");
      ready = true;
      clearTimeout(deadline);
      callback(hint, channel);
    };
    try {
      await (channel === "quic" ? transport(lifetime, receive) : events(lifetime, receive));
      if (!signal.aborted) throw new Error("disconnected");
    } catch (error) {
      if (signal.aborted) return;
      const missing = error instanceof Error && error.message === "unsupported_transport";
      if (channel !== "quic" || ready || (!missing && !handshake.signal.aborted)) throw error;
    } finally {
      clearTimeout(deadline);
      handshake.abort();
    }
  }
}
