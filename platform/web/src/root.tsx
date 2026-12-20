import { createSignal, onSettled, Show } from "solid-js";
import { Client } from "./client.ts";
import { demo } from "./messages.ts";
import type { State } from "./model.ts";
import { Gate } from "./gate.tsx";
import { Workspace } from "./workspace.tsx";

type Opened = { state: State; readonly: boolean };

export function Root() {
  const [client, setClient] = createSignal(new Client());
  const [active, setActive] = createSignal<Opened>();
  const [error, setError] = createSignal("");
  const channel = !demo && globalThis.BroadcastChannel ? new BroadcastChannel("sillok-lock") : undefined;
  let hidden: ReturnType<typeof setTimeout> | undefined;

  function lock(reason = "", broadcast = false): void {
    if (broadcast) channel?.postMessage("lock");
    clearTimeout(hidden);
    hidden = undefined;
    client().stop();
    setActive(undefined);
    setError(reason);
    setClient(new Client());
    if (location.hash) history.replaceState(null, "", "/");
    document.title = "Sillok";
  }

  function visibility(): void {
    if (!active()) return;
    if (!document.hidden) { clearTimeout(hidden); hidden = undefined; }
    else hidden ??= setTimeout(() => lock("", true), 5 * 60_000);
    const worker = client();
    void worker.call("foreground", !document.hidden).catch(() => { if (worker === client()) lock("worker_stopped"); });
  }

  onSettled(() => {
    const onHide = () => { if (active()) lock(); };
    const onMessage = (event: MessageEvent<unknown>) => { if (event.data === "lock") lock(); };
    channel?.addEventListener("message", onMessage);
    document.addEventListener("visibilitychange", visibility);
    window.addEventListener("online", visibility);
    window.addEventListener("pagehide", onHide);
    navigator.serviceWorker?.addEventListener("message", visibility);
    return () => {
      clearTimeout(hidden);
      channel?.close();
      document.removeEventListener("visibilitychange", visibility);
      window.removeEventListener("online", visibility);
      window.removeEventListener("pagehide", onHide);
      navigator.serviceWorker?.removeEventListener("message", visibility);
      client().stop();
    };
  });

  return <Show when={active()} keyed fallback={
    <Show when={client()} keyed>{worker =>
      <Gate client={worker} error={error()} lock={lock} opened={(state, readonly) => { setActive({ state, readonly }); if (document.hidden) visibility(); }} />
    }</Show>
  }>{session => <Workspace client={client()} initial={session.state} readonly={session.readonly} lock={lock}
      restrict={state => { if (active() === session) setActive({ state, readonly: session.readonly }); }} />}</Show>;
}
