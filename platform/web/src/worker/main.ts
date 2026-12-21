// The only owner of the vault, encryption keys and HTTP continuations.
import init, { pairing, recovery_kit } from "../wasm/sillok.js";
import { demo, type Call, type Event } from "../messages.ts";
import { Lifetime } from "../lifetime.ts";
import { inspect, Session } from "./session.ts";
import { Serial } from "./serial.ts";
import { Sync } from "./sync.ts";

const send = (event: Event) => postMessage(event);
const session = new Session();
const writer = new Serial(32);
const sync = new Sync(session, writer, send);
const edits = new Set(["acknowledge", "archive", "patch", "save", "act", "click", "mute", "travel", "draft"]);
let active = false;
let visible = true;

/** Drop the WASM heap even if a foreground page misses its own timer. */
function expire(lifetime: Lifetime): void {
  const remaining = lifetime.remaining();
  if (remaining > 0) {
    setTimeout(() => expire(lifetime), Math.ceil(remaining));
    return;
  }
  session.close();
  send({ event: "sealed", code: "unlock_expired" });
  close();
}

async function local(call: Call): Promise<unknown> {
  switch (call.kind) {
    case "inspect": return inspect();
    case "kit":
      if (demo) throw new Error("offline_only");
      await init();
      return recovery_kit();
    case "unlock": {
      const state = await session.unlock(call.body);
      if (state.grant) expire(new Lifetime(state.grant));
      active = true;
      sync.foreground(visible);
      return state;
    }
    case "alerts": {
      if (!visible || demo || session.readonly) return { alerts: [], wake: null };
      try { return JSON.parse(session.vault.dispatch("alerts", "")); }
      finally { await session.checkpoint(); }
    }
    case "backup": return session.backup();
    case "erase":
      sync.foreground(false);
      await session.erase(call.body);
      active = false;
      return;
    case "qr":
      if (!active) throw new Error("vault_unavailable");
      return pairing(call.body);
    case "request": case "open": case "preview": case "compare": case "commit": case "copy": case "transport": case "forget": {
      const write = call.kind === "request" ? edits.has(call.body.request) :
        call.kind !== "open" && call.kind !== "preview" && call.kind !== "compare";
      if (session.readonly && write) throw new Error("read_only");
      if (call.kind === "forget") await session.revoke();
      const action = call.kind === "commit" ? "save" : call.kind;
      let result: unknown;
      try {
        result = JSON.parse(session.vault.dispatch(action, JSON.stringify(call.body ?? null)));
      } finally {
        if (write) await session.checkpoint();
      }
      if (write) {
        if (call.kind === "transport" || call.kind === "forget") sync.foreground(visible);
        else if (call.kind !== "request" || call.body.request !== "draft")
          sync.wake(false, call.kind === "request" && call.body.request === "patch" ? 200 : 0);
      }
      if (call.kind === "request") {
        if (!result || typeof result !== "object" || !("reply" in result)) throw new Error("invalid_request");
        return "payload" in result ? result.payload : undefined;
      }
      return result;
    }
    default: throw new Error("invalid_request");
  }
}

async function route(call: Call): Promise<unknown> {
  if (active) session.check();
  switch (call.kind) {
    case "foreground":
      visible = call.body;
      if (active) sync.foreground(visible);
      return;
    case "begin": case "exchange": case "control":
      if (!active) throw new Error("vault_unavailable");
      return sync.command(call.kind, call.body);
    default:
      return writer.run(() => local(call));
  }
}

addEventListener("message", (event: MessageEvent<Call>) => {
  const call = event.data;
  void route(call).then(value => send({ event: "reply", id: call.id, value })).catch((error: unknown) => {
    const message = error instanceof Error ? error.message : "";
    const fatal = session.failed || error instanceof WebAssembly.RuntimeError ||
      (active && message === "unlock_expired");
    const code = /^[\w .,:#-]{1,160}$/.test(message) ? message : "request_failed";
    send({ event: "error", id: call.id, code, fatal });
    if (fatal) close();
  });
});
