import { createSignal, onSettled, Show } from "solid-js";
import { Client } from "./client.ts";
import { demo } from "./messages.ts";
import type { State } from "./model.ts";
import { Gate } from "./gate.tsx";
import { Mark, explain } from "./ui.tsx";
import { Workspace } from "./workspace.tsx";

type Opened = { state: State; readonly: boolean };

export function Root() {
  // A failed import must wait for an explicit retry, even if the worker never became ready.
  function connect(): Client | undefined {
    try { return new Client(lock); }
    catch { return undefined; }
  }

  const [client, setClient] = createSignal(connect());
  const [active, setActive] = createSignal<Opened>();
  const [error, setError] = createSignal("");
  const channel = !demo && globalThis.BroadcastChannel ? new BroadcastChannel("sillok-lock") : undefined;
  let hidden: ReturnType<typeof setTimeout> | undefined;

  function close(reason: string): void {
    clearTimeout(hidden);
    hidden = undefined;
    client()?.stop();
    setActive(undefined);
    setError(reason);
    setClient(undefined);
    if (location.hash) history.replaceState(null, "", "/");
    document.title = "Sillok";
  }

  function lock(reason = "", broadcast = false): void {
    if (broadcast) channel?.postMessage("lock");
    close(reason);
    if (!reason) setClient(connect());
  }

  function visibility(): void {
    const worker = client();
    if (!worker || !active()) return;
    if (!document.hidden) { clearTimeout(hidden); hidden = undefined; }
    else hidden ??= setTimeout(() => lock("", true), 5 * 60_000);
    void worker.call("foreground", !document.hidden).catch(() => { if (worker === client()) lock("worker_stopped"); });
  }

  onSettled(() => {
    // Drop credentials and recovery forms before the page can enter the history cache.
    // Only a restored page needs a new worker. Closing a tab does not start one.
    const onHide = () => close("");
    const onShow = (event: PageTransitionEvent) => { if (event.persisted) lock(); };
    const onMessage = (event: MessageEvent<unknown>) => { if (client() && event.data === "lock") lock(); };
    channel?.addEventListener("message", onMessage);
    document.addEventListener("visibilitychange", visibility);
    window.addEventListener("online", visibility);
    window.addEventListener("pagehide", onHide);
    window.addEventListener("pageshow", onShow);
    navigator.serviceWorker?.addEventListener("message", visibility);
    return () => {
      clearTimeout(hidden);
      channel?.close();
      document.removeEventListener("visibilitychange", visibility);
      window.removeEventListener("online", visibility);
      window.removeEventListener("pagehide", onHide);
      window.removeEventListener("pageshow", onShow);
      navigator.serviceWorker?.removeEventListener("message", visibility);
      client()?.stop();
    };
  });

  return <Show when={client()} keyed fallback={
    <main class="gate"><section class="welcome">
      <Mark large />
      <h1>Vault closed</h1>
      <p role="alert">{explain(error() || "worker_stopped")}</p>
      <button class="primary" onClick={() => lock()}>Retry</button>
    </section></main>
  }>{worker => <Show when={active()} keyed fallback={
    <Gate client={worker} lock={lock} opened={(state, readonly) => {
      if (client() !== worker) return;
      setActive({ state, readonly });
      if (document.hidden) visibility();
    }} />
  }>{session => <Workspace client={worker} initial={session.state} readonly={session.readonly} lock={lock}
      restrict={state => { if (active() === session) setActive({ state, readonly: session.readonly }); }} />}</Show>}</Show>;
}
