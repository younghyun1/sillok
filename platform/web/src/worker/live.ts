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
  }));
  signal.throwIfAborted();
  if (typeof ticket !== "string" || !/^[A-Za-z0-9_-]{43}$/.test(ticket)) throw new Error("invalid_notice");
  const client = new WebTransport(location.origin + "/v2/events/quic");
  const close = () => client.close();
  signal.addEventListener("abort", close, { once: true });
  const closed = client.closed.catch(() => undefined);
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
    await closed;
  }
}

/** Only one listener exists. A server must send Ready before any invalidation is accepted. */
export async function listen(quic: boolean, signal: AbortSignal, callback: Notify): Promise<void> {
  const handshake = new AbortController();
  const lifetime = AbortSignal.any([signal, handshake.signal]);
  let ready = false;
  const deadline = setTimeout(() => handshake.abort(), 15_000);
  const receive = (hint: Hint) => {
    if (lifetime.aborted) return;
    if (ready === (hint === "ready")) throw new Error("invalid_notice");
    ready = true;
    clearTimeout(deadline);
    callback(hint);
  };
  try {
    await (quic ? transport(lifetime, receive) : events(lifetime, receive));
    if (!signal.aborted) throw new Error("disconnected");
  } finally {
    clearTimeout(deadline);
    handshake.abort();
  }
}
