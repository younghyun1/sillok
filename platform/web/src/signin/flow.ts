import { createContext, createSignal, useContext } from "solid-js";
import { callback, passkey, post, supported, token, type Action, type Codes, type Methods, type Pair,
  type Start, type Target } from "./api.ts";

type Page = Start | Methods | Pair | Codes | { step: "changed" | "sent" | "expired" | "failed" }
  | { step: "return"; url: string };
export const Context = createContext<ReturnType<typeof createFlow>>();
export const useFlow = () => useContext(Context);

function failure(reason: unknown): string {
  if (reason instanceof DOMException && ["AbortError", "NotAllowedError", "InvalidStateError"].includes(reason.name))
    return "Passkey verification was cancelled or unavailable. Check your device and try again.";
  switch (reason instanceof Error ? reason.message : "") {
    case "sign_in_required": return "Check your sign-in details and use a fresh code. If the request expired, start again in Sillok.";
    case "password_policy": return "Choose a longer, less common password. Avoid repetition and your account name.";
    case "busy": return "Too many requests. Wait a minute before trying again.";
    case "stale_stream": return "That name or sign-in method is unavailable.";
    case "access_denied": return "Check the service address and your enrollment code, then start again.";
    default: return "Sillok could not confirm the request. Check your connection and try again.";
  }
}

/** Keep one active ceremony. Abandon pending work when the browser leaves or the timer expires. */
export function createFlow(fragment: string) {
  let state: string | null = fragment ? fragment.slice(1) : null;
  let target: Target = null;
  let controller: AbortController | undefined;
  let timeout: ReturnType<typeof setTimeout> | undefined;
  let ended = false;
  const [page, setPage] = createSignal<Page>();
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal("");
  const [keys, setKeys] = createSignal(false);

  function close(next: Page = { step: "expired" }): void {
    ended = true;
    state = null;
    clearTimeout(timeout);
    controller?.abort();
    controller = undefined;
    for (const form of document.forms) form.reset();
    setBusy(false);
    setError("");
    setPage(next);
  }

  async function send(action: Action): Promise<void> {
    if (controller || ended) return;
    const pending = new AbortController();
    controller = pending;
    setBusy(true);
    setError("");
    try {
      let reply = await post(action, pending.signal);
      if (reply.step === "sign" || reply.step === "create") reply = await passkey(reply, pending.signal);
      if (pending.signal.aborted) return;
      switch (reply.step) {
        case "start":
          if ((reply.target === null) !== (state === null)) throw new Error("invalid_response");
          target = reply.target;
          setKeys(reply.passkeys && supported);
          setPage(reply);
          break;
        case "web": {
          if (target !== "web" || reply.state !== state || !token.test(reply.code)) throw new Error("invalid_response");
          const channel = new BroadcastChannel("sillok-account");
          channel.postMessage({ state, code: reply.code });
          channel.close();
          close({ step: "sent" });
          window.close();
          break;
        }
        case "approved": {
          const url = callback(reply.redirect, state, target);
          close({ step: "return", url });
          timeout = setTimeout(() => close(), 60_000);
          location.replace(url);
          break;
        }
        case "changed": close(reply); break;
        case "pair": case "codes": case "methods": setPage(reply); break;
        default: throw new Error("invalid_response");
      }
    } catch (reason) {
      if (!ended) {
        setPage({ step: "failed" });
        setError(failure(reason));
      }
    } finally {
      if (controller === pending) {
        controller = undefined;
        setBusy(false);
      }
    }
  }

  function start(): void {
    if (ended || controller) return;
    if (state !== null && !token.test(state)) { close(); return; }
    clearTimeout(timeout);
    timeout = setTimeout(() => close(), 300_000);
    void send({ action: "open", state });
  }

  return { page, state: () => state, keys, error, setError, busy, start, send, close: () => close() };
}
