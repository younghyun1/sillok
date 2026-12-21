import { createSignal, Match, onSettled, Show, Switch } from "solid-js";
import { ArrowRight, FileLock2, ShieldCheck } from "lucide";
import type { Client } from "./client.ts";
import { demo, type Access, type Opened } from "./messages.ts";
import { current as remembered, revoke } from "./trusted.ts";
import { explain, Icon, Mark } from "./ui.tsx";

type Mode = "opening" | "unlock" | "create" | "recover" | "import" | "read";
type Props = {
  client: Client; lock: (reason?: string, broadcast?: boolean) => void;
  notice: string;
  opened: (opened: Opened, resume?: string) => void;
};

export function Gate(props: Props) {
  const [mode, setMode] = createSignal<Mode>("opening");
  const [exists, setExists] = createSignal(false);
  const [durable, setDurable] = createSignal(false);
  const [busy, setBusy] = createSignal(false);
  const [message, setMessage] = createSignal("");
  const [kit, setKit] = createSignal("");
  const [other, setOther] = createSignal(false);
  const [duration, setDuration] = createSignal<number>(24);
  const enroll = () => mode() === "create" || mode() === "recover";
  const file = () => mode() === "import" || mode() === "read";

  async function choose(next: Mode): Promise<void> {
    if (busy()) return;
    setMode(next);
    setMessage("");
    setOther(false);
    setKit("");
    if (next === "create" || next === "recover") {
      setBusy(true);
      try { setKit(await props.client.call("kit", undefined)); }
      catch (error) { setMessage(explain(error)); }
      finally { setBusy(false); }
    }
  }

  async function open(answer: Access): Promise<void> {
    setBusy(true);
    setMessage("");
    const worker = props.client;
    try {
      const session = await worker.call("unlock", answer);
      props.opened(session, "resume" in answer ? answer.resume : undefined);
    } catch (error) {
      // Closing the tab cancels an in-flight restore. Only a live worker can reject the
      // stored credential. Explicit locks and worker failures are handled by Root.
      if (worker.stopped) return;
      const occupied = error instanceof Error && error.message === "other_tab";
      setOther(occupied);
      if ("resume" in answer) {
        setMode("unlock");
        if (!occupied) {
          void revoke(answer.resume).catch(() => setMessage(explain("unlock_cleanup")));
          setMessage("Your trusted unlock ended. Enter your local password to continue.");
        } else setMessage(explain(error));
      } else setMessage(explain(error));
      setBusy(false);
    }
  }

  onSettled(() => {
    if (!globalThis.isSecureContext) {
      setMessage("Open Sillok on a dedicated HTTPS origin to use an encrypted vault.");
      return;
    }
    if (demo) {
      void open({ password: "", recovery: "", previous: "", readonly: false });
      return;
    }
    void props.client.call("inspect", undefined).then(({ exists, durable }) => {
      setExists(exists);
      setDurable(durable);
      const next = !durable ? "read" : exists ? "unlock" : "create";
      const resume = next === "unlock" ? remembered() : undefined;
      if (resume) void open({ resume });
      else if (next === "create") void choose(next);
      else setMode(next);
    }).catch(error => setMessage(explain(error)));
  });

  function submit(form: HTMLFormElement): void {
    if (busy()) return;
    const data = new FormData(form);
    const password = String(data.get("password") ?? "");
    if (enroll() && (password.trim().length < 15 || password !== data.get("confirm"))) {
      setMessage("Choose a password with at least 15 characters and enter it twice.");
      return;
    }
    const proof = String(data.get("proof") ?? "").trim().toUpperCase();
    if (enroll() && (proof.length !== 8 || !kit().endsWith(proof))) {
      setMessage("Enter the final eight characters of the new recovery kit.");
      return;
    }
    const backup = data.get("backup");
    if (file() && (!(backup instanceof File) || !backup.size)) {
      setMessage("Choose a Sillok browser export.");
      return;
    }
    void open({ password, recovery: kit(), previous: String(data.get("previous") ?? "").trim(),
      readonly: mode() === "read", ...(mode() === "unlock" ? { hours: duration() } : {}), ...(file() && backup instanceof File ? { file: backup } : {}) });
    form.reset();
  }

  return <main class="gate">
    <section class="welcome">
      <Mark large />
      <Switch>
        <Match when={mode() === "opening"}><p role="status">{demo ? "Opening the example…" : "Opening local storage…"}</p></Match>
        <Match when={mode() === "unlock"}>
          <h1>Unlock your vault</h1><p>Your local password stays on this device.</p>
        </Match>
        <Match when={mode() === "create"}>
          <h1>Create a local vault</h1>
          <p>Keep tasks and routines together. Sign in later to sync or join a shared list.</p>
        </Match>
        <Match when={mode() === "recover"}>
          <h1>Recover this vault</h1><p>Recovery replaces the database key and signs this device out locally. Sign in again to end its old server sessions. Keep the old key for earlier backups.</p>
        </Match>
        <Match when={mode() === "import"}>
          <h1>Restore an export</h1><p>This transfers the original device identity. Retire the old copy before syncing.</p>
        </Match>
        <Match when={mode() === "read"}>
          <h1>Read an export</h1>
          <p>No changes are saved. A local encrypted file stays in memory until you lock this tab.</p>
          <Show when={!durable()}><p role="alert">Persistent storage or Web Locks are unavailable.</p></Show>
        </Match>
      </Switch>
      <Show when={mode() !== "opening" ? mode() : undefined} keyed>{current => <>
        <form class="stack" onSubmit={event => { event.preventDefault(); submit(event.currentTarget); }}>
          <Show when={file()}><label>Encrypted export<input name="backup" type="file" required /></label></Show>
          <Show when={current === "recover"}>
            <label>Previous recovery kit<input name="previous" type="password" autocomplete="off" required /></label>
          </Show>
          <label>{enroll() ? "New local password" : "Local password"}
            <input name="password" type="password" autocomplete={enroll() ? "new-password" : "current-password"}
              minlength={enroll() ? 15 : 1} maxlength={1024} required />
          </label>
          <Show when={current === "unlock"}>
            <label>Keep unlocked on this browser
              <select value={String(duration())} disabled={busy()} onChange={e => setDuration(Number(e.currentTarget.value))}>
                <option value="24">24 hours</option>
                <option value="8">8 hours</option>
                <option value="1">1 hour</option>
                <option value="0">This tab only (shared device)</option>
              </select>
            </label>
            <small>{duration() ? "Only on a trusted device. Anyone using this profile can reopen Sillok until time runs out or you choose Lock Vault."
              : "Reloading or closing this tab locks the vault. Hidden tabs lock after five minutes."}</small>
          </Show>
          <Show when={enroll()}>
            <label>Confirm password<input name="confirm" type="password" autocomplete="new-password" required /></label>
            <small>Use 15 characters or more. Keep the following recovery kit separate from this device.</small>
            <output class="secret" aria-label="New recovery kit">{kit()}</output>
            <label>Final eight characters<input name="proof" type="password" autocomplete="off" required /></label>
          </Show>
          <Show when={current === "create" || current === "import"}>
            <small>Development build. Use test data while the encryption and recovery flows await independent review. Browsers can evict offline data.</small>
          </Show>
          <button class="primary wide" disabled={busy() || (enroll() && !kit())}>
            {busy() ? "Working…" : ({ create: "Create vault", recover: "Recover vault", unlock: "Unlock", import: "Restore", read: "Open read-only", opening: "Opening" })[current]}
            <Icon name={ArrowRight} />
          </button>
        </form>
        <div class="gate-links">
          <Show when={current === "unlock"}><button disabled={busy()} onClick={() => void choose("recover")}>Use recovery kit</button></Show>
          <Show when={current === "create"}><button disabled={busy()} onClick={() => void choose("import")}>Restore an export</button></Show>
          <Show when={current !== "read"}><button disabled={busy()} onClick={() => void choose("read")}>Read an export</button></Show>
          <Show when={durable() && current !== "unlock" && current !== "create"}>
            <button disabled={busy()} onClick={() => void choose(exists() ? "unlock" : "create")}>Back</button>
          </Show>
        </div>
      </>}</Show>
      <Show when={!message() && props.notice && mode() === "unlock"}><p role="status">{props.notice}</p></Show>
      <Show when={message()}><p role="alert">{message()}</p></Show>
      <Show when={message() && !busy() && (mode() === "opening" || (enroll() && !kit()))}>
        <button class="outline" onClick={() => props.lock()}>Retry</button>
      </Show>
      <Show when={other()}>
        <button class="outline" onClick={() => props.lock("", true)}>Lock all tabs</button>
      </Show>
      <footer class="privacy"><Icon name={file() ? FileLock2 : ShieldCheck} /> {demo ? "Ephemeral example" : "Encrypted on this device"}</footer>
    </section>
  </main>;
}
