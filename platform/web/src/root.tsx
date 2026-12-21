import { createSignal, onSettled, Show } from "solid-js";
import { Client } from "./client.ts";
import { demo, type Opened } from "./messages.ts";
import { Lifetime } from "./lifetime.ts";
import { current, pointer, remember, revoke } from "./trusted.ts";
import { Gate } from "./gate.tsx";
import { Mark, explain } from "./ui.tsx";
import { Workspace } from "./workspace.tsx";

export function Root() {
  // A failed import must wait for an explicit retry, even if the worker never became ready.
  function connect(): Client | undefined {
    try { return new Client(lock); }
    catch { return undefined; }
  }

  const [client, setClient] = createSignal(connect());
  const [active, setActive] = createSignal<Opened>();
  const [error, setError] = createSignal("");
  const [notice, setNotice] = createSignal("");
  const channel = !demo && globalThis.BroadcastChannel ? new BroadcastChannel("sillok-lock") : undefined;
  let hidden: ReturnType<typeof setTimeout> | undefined;
  let deadline: ReturnType<typeof setTimeout> | undefined;
  let lifetime: Lifetime | undefined;

  function close(reason: string): void {
    clearTimeout(hidden);
    clearTimeout(deadline);
    hidden = undefined;
    lifetime = undefined;
    client()?.stop();
    setActive(undefined);
    setError(reason);
    setClient(undefined);
    if (location.hash) history.replaceState(null, "", "/");
    document.title = "Sillok";
  }

  function forget(id?: string): void {
    void revoke(id).catch(() => setNotice(explain("unlock_cleanup")));
  }

  function lock(reason = "", broadcast = false): void {
    const expired = reason === "unlock_expired";
    if (broadcast) channel?.postMessage("lock");
    setNotice(expired ? explain("unlock_expired") : "");
    if (!demo && (broadcast || reason)) forget(lifetime?.grant.id);
    close(expired ? "" : reason);
    if (!reason || expired) setClient(connect());
  }

  /** Wake and input checks cover suspension, delayed timers and revocation in another tab. */
  function check(event?: Event): boolean {
    if (!lifetime) return true;
    const expired = lifetime.remaining() <= 0;
    // Storage events and visibility transitions cover cross-tab changes. Keep disk lookups
    // out of normal typing and pointer activity.
    const localInput = event?.type === "keydown" || event?.type === "pointerdown" || event?.type === "click";
    if (!expired && (localInput || current() === lifetime.grant.id)) return true;
    event?.stopImmediatePropagation();
    event?.preventDefault();
    lock(expired ? "unlock_expired" : "");
    return false;
  }

  function schedule(): void {
    clearTimeout(deadline);
    if (lifetime && check()) deadline = setTimeout(schedule, Math.ceil(lifetime.remaining()));
  }

  function activate(worker: Client, session: Opened, resume?: string): void {
    if (worker.stopped || client() !== worker) return;
    if (session.grant) {
      if (resume && (current() !== resume || session.grant.id !== resume)) {
        lock();
        return;
      }
      if (resume || remember(session.grant)) {
        lifetime = new Lifetime(session.grant);
        if (!check()) return;
        schedule();
      } else {
        forget(session.grant.id);
        session = { state: session.state, readonly: session.readonly, unavailable: true };
      }
    }
    setActive(session);
    if (document.hidden) visibility();
  }

  function visibility(): void {
    const worker = client();
    if (!worker || worker.stopped || !active() || !check()) return;
    if (!document.hidden) { clearTimeout(hidden); hidden = undefined; }
    else if (!lifetime) hidden ??= setTimeout(() => lock("", true), 5 * 60_000);
    void worker.call("foreground", !document.hidden).catch(() => {
      // pagehide intentionally rejects pending calls. A late rejection must never revoke
      // the durable grant on a normal reload or while closing the last browser window.
      if (!worker.stopped && worker === client()) lock("worker_stopped");
    });
  }

  onSettled(() => {
    // Drop credentials and recovery forms before the page can enter the history cache.
    // Only a restored page needs a new worker. Closing a tab does not start one.
    const onHide = () => close("");
    const onShow = (event: PageTransitionEvent) => { if (event.persisted) lock(); };
    const onMessage = (event: MessageEvent<unknown>) => { if (client() && event.data === "lock") lock(); };
    const revoked = (event: StorageEvent) => { if (!event.key || event.key === pointer) check(); };
    const guard = (event: Event) => { check(event); };
    const controls = new AbortController();
    const options = { capture: true, signal: controls.signal };
    for (const event of ["focus", "keydown", "pointerdown", "click"]) window.addEventListener(event, guard, options);
    window.addEventListener("storage", revoked, options);
    channel?.addEventListener("message", onMessage);
    document.addEventListener("visibilitychange", visibility);
    window.addEventListener("online", visibility);
    window.addEventListener("pagehide", onHide);
    window.addEventListener("pageshow", onShow);
    navigator.serviceWorker?.addEventListener("message", visibility);
    return () => {
      clearTimeout(hidden);
      clearTimeout(deadline);
      controls.abort();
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
    <Gate client={worker} lock={lock} notice={notice()} opened={(session, resume) => activate(worker, session, resume)} />
  }>{session => <Workspace client={worker} initial={session.state} readonly={session.readonly} lock={lock}
      until={session.grant?.until} unavailable={Boolean(session.unavailable)} restrict={state => {
        if (active() !== session) return;
        const old = session.state;
        if (state.profile !== old.profile || state.device !== old.device || (session.grant && state.account !== old.account)) {
          lock("", true);
          return;
        }
        setActive({ ...session, state });
      }} />}</Show>}</Show>;
}
