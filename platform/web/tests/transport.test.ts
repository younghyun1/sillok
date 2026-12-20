import { strict as assert } from "node:assert";
import { test } from "node:test";
import { listen } from "../src/worker/live.ts";

/** All interfaces are local doubles. No network, cookies or credentials leave this process. */
function install(values: Record<string, unknown>): () => void {
  const prior = Object.keys(values).map(key => [key, Object.getOwnPropertyDescriptor(globalThis, key)] as const);
  for (const [key, value] of Object.entries(values)) {
    Object.defineProperty(globalThis, key, { value, configurable: true });
  }
  return () => {
    for (const [key, old] of prior) {
      if (old) Object.defineProperty(globalThis, key, old);
      else Reflect.deleteProperty(globalThis, key);
    }
  };
}

test("missing WebTransport opens one SSE stream and reports its actual channel", async () => {
  let opened = 0;
  let closed = 0;
  const stop = new AbortController();
  class Source {
    onmessage?: (event: { data: string }) => void;
    constructor(path: string) {
      assert.equal(path, "/v2/events");
      opened++;
      queueMicrotask(() => this.onmessage?.({ data: '{"type":"ready"}' }));
    }
    close() { closed++; }
  }
  const restore = install({ WebTransport: undefined, EventSource: Source });
  try {
    const received: string[] = [];
    await listen(true, stop.signal, (hint, channel) => { received.push(channel + "/" + hint); stop.abort(); });
    assert.deepEqual(received, ["sse/ready"]);
    assert.equal(opened, 1);
    assert.equal(closed, 1);
  } finally { restore(); }
});

test("a rejected or malformed ticket never authorizes an alternate feed", async () => {
  const stop = new AbortController();
  for (const [status, failure] of [[401, /sign_in_required/], [403, /access_denied/], [200, /invalid_notice/]] as const) {
    const restore = install({
      WebTransport: class {}, EventSource: class { constructor() { assert.fail("unexpected SSE"); } },
      location: { origin: "https://test.invalid" },
      fetch: async () => new Response('"bad"', { status, headers: { "Content-Type": "application/json" } }),
    });
    try { await assert.rejects(listen(true, stop.signal, () => assert.fail("unexpected event")), failure); }
    finally { restore(); }
  }
});
