import { listen } from "../../src/worker/live.ts";
import { request } from "../../src/worker/http.ts";

export interface Setup {
  stream: string; generation: string; certificate: number[]; uploads: string[];
  quic: boolean; idle: number;
}
export interface Trace {
  ready: number[]; current: number[]; hint: number[]; download: number[]; protocols: string[];
}
interface Accepted { cursor: { generation: string; position: number } }
type Upload = { batch: { changes: unknown[] } };
type Page = { entries: { object: unknown }[]; head: number };

const sleep = (ms: number) => new Promise<void>(resolve => setTimeout(resolve, ms));

/** Only this synthetic worker trusts the random, short-lived lab certificate. */
async function pin(raw: number[]): Promise<void> {
  if (!globalThis.WebTransport) throw new Error("Missing WebTransport in dedicated workers");
  const hash = await crypto.subtle.digest("SHA-256", new Uint8Array(raw));
  const Transport = globalThis.WebTransport;
  class Pinned extends Transport {
    constructor(url: string) {
      super(url, { serverCertificateHashes: [{ algorithm: "sha-256", value: hash }] });
    }
  }
  Object.defineProperty(globalThis, "WebTransport", { value: Pinned });
}

/** The parent records browser counters without generating requests or periodic messages. */
async function rest(): Promise<void> {
  await sleep(2000);
  const settled = Promise.withResolvers<void>();
  globalThis.addEventListener("message", () => settled.resolve(), { once: true });
  globalThis.postMessage({ phase: "idle" });
  await settled.promise;
}

async function iteration(options: Setup, trace: Trace, index: number, body: string): Promise<void> {
  const stop = new AbortController();
  const connected = Promise.withResolvers<number>();
  const invalidated = Promise.withResolvers<number>();
  const zero = performance.now();
  let failure: unknown;
  const feed = listen(options.quic, stop.signal, (notice, channel) => {
    if (channel !== (options.quic ? "quic" : "sse")) throw new Error("Fallback during paired trial");
    if (notice === "ready") connected.resolve(performance.now());
    else if (notice === "changed") invalidated.resolve(performance.now());
    else throw new Error("Unexpected notice during paired trial");
  }).catch((reason: unknown) => {
    failure = reason;
    connected.reject(reason);
    invalidated.reject(reason);
  });
  // A handshake failure also rejects the later hint. Observe both promises immediately.
  void invalidated.promise.catch(() => undefined);
  try {
    const ready = await connected.promise;
    trace.ready.push(ready - zero);
    const heads = JSON.parse(await request({ path: "streams", method: "GET", body: null, limit: 32768 })) as Accepted[];
    trace.current.push(performance.now() - zero);
    const prior = heads[0]?.cursor;
    if (prior?.generation !== options.generation || prior.position !== index) throw new Error("Stale cursor");
    if (index + 1 === options.uploads.length && options.idle) await rest();
    const path = "streams/" + options.stream + "/changes";
    const started = performance.now();
    const timeout = setTimeout(() => invalidated.reject(new Error("Missing invalidation")), 15_000);
    let reply: string;
    let hint: number;
    try {
      [reply, hint] = await Promise.all([
        request({ path, method: "POST", body, limit: 32768 }), invalidated.promise,
      ]);
    } finally {
      clearTimeout(timeout);
    }
    trace.hint.push(hint - started);
    const next = (JSON.parse(reply) as Accepted).cursor;
    if (next.generation !== prior.generation || next.position !== index + 1) throw new Error("Wrong receipt");
    const range = new URLSearchParams({ generation: options.generation, after: String(index), through: String(index + 1) });
    const page = JSON.parse(await request({
      path: path + "?" + range.toString(), method: "GET", body: null, limit: 2 * 1024 * 1024,
    })) as Page;
    const expected = (JSON.parse(body) as Upload).batch.changes[0];
    if (page.head !== next.position || page.entries.length !== 1 ||
        JSON.stringify(page.entries[0]?.object) !== JSON.stringify(expected)) throw new Error("Ciphertext mismatch");
    trace.download.push(performance.now() - started);
  } finally {
    stop.abort();
    await feed;
  }
  if (failure) throw failure;
}

async function run(options: Setup): Promise<Trace> {
  if (options.quic) await pin(options.certificate);
  performance.setResourceTimingBufferSize(1024);
  const trace: Trace = { ready: [], current: [], hint: [], download: [], protocols: [] };
  for (const [i, body] of options.uploads.entries()) {
    if (i && i % 20 === 0) await sleep(61_000);
    await iteration(options, trace, i, body);
  }
  const requests = performance.getEntriesByType("resource") as PerformanceResourceTiming[];
  trace.protocols = [...new Set(requests.filter(r => new URL(r.name).pathname.startsWith("/v2/"))
    .map(r => r.nextHopProtocol).filter(Boolean))];
  return trace;
}

globalThis.addEventListener("message", (event: MessageEvent<Setup>) => {
  void run(event.data).then(trace => globalThis.postMessage({ phase: "done", trace }),
    (e: unknown) => globalThis.postMessage({ phase: "failed", code: e instanceof Error ? e.message : "transport_error" }));
}, { once: true });
