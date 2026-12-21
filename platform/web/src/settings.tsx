import { createEffect, createSignal, For, onSettled, Show } from "solid-js";
import { useNavigate } from "@solidjs/router";
import { ArrowLeft, Download, ShieldCheck } from "lucide";
import type { Result } from "./model.ts";
import { useWorkspace } from "./workspace.tsx";
import { Dialog, download, explain, Icon } from "./ui.tsx";
import { Account, type ControlAction } from "./account.tsx";
import { Sharing } from "./sharing.tsx";
import { vaultMiB } from "./worker/files.ts";
import { demo, type Local } from "./messages.ts";
import { today } from "./calendar.ts";

type Prompt = { label: string; resolve: (answer: boolean) => void };

export default function Settings() {
  const app = useWorkspace();
  const navigate = useNavigate();
  const [layers, setLayers] = createSignal<Local["security"][1]>([]);
  const connection = app.sync.info;
  const [confirm, setConfirm] = createSignal<Prompt>();
  const [pending, setPending] = createSignal(false);
  const [error, setError] = createSignal("");
  const labels = ["system", "light", "dark", "contrast"] as const;

  function ask(label: string): Promise<boolean> {
    return new Promise(resolve => setConfirm({ label, resolve }));
  }
  function answer(value: boolean): void {
    confirm()?.resolve(value);
    setConfirm(undefined);
  }
  onSettled(() => () => confirm()?.resolve(false));
  const control: ControlAction = async (action, confirmation): Promise<Result | undefined> => {
    if (pending()) return;
    setError("");
    setPending(true);
    try {
      if (confirmation && !await ask(confirmation)) return;
      const result = await app.client.call("control", action);
      app.reload();
      if (result.result === "done" && action.action !== "catch_up") app.say({ text: action.action === "accept"
        ? "Archive connected. Keep this tab open while its history downloads." : "Updated" });
      return result;
    } catch (reason) {
      if (reason instanceof Error && reason.message === "sign_in_required" && connection()?.signed_in) {
        setError("Choose Verify again in Account, then retry within five minutes on this device.");
      } else setError(explain(reason));
      onSettled(() => document.getElementById("sync-error")?.scrollIntoView({ block: "nearest" }));
      return;
    }
    finally { setPending(false); }
  };

  createEffect(() => app.refresh(), () => {
    if (demo || app.readonly) return;
    let active = true;
    void app.client.request("security", undefined).then(value => { if (active) setLayers(value); }).catch(app.fail);
    return () => { active = false; };
  });

  return <section class="page settings">
    <div class="heading">
      <button class="square" aria-label="Back to Today" onClick={() => { app.filter({ pane: "today" }); void navigate("/"); }}>
        <Icon name={ArrowLeft} />
      </button>
      <h1>Settings</h1>
    </div>
    <section class="panel stack">
      <h2>Appearance</h2>
      <div class="segments"><For each={labels}>{theme => <button aria-pressed={app.prefs().theme === theme ? "true" : "false"}
        onClick={() => app.appearance({ ...app.prefs(), theme })}>{theme === "contrast" ? "High contrast" : theme}</button>}</For></div>
      <label class="check"><input type="checkbox" checked={app.prefs().compact}
        onChange={e => app.appearance({ ...app.prefs(), compact: e.currentTarget.checked })} />Compact rows</label>
      <label class="check"><input type="checkbox" checked={app.prefs().reduce}
        onChange={e => app.appearance({ ...app.prefs(), reduce: e.currentTarget.checked })} />Reduce motion</label>
      <Show when={layers().length > 0}>
      <section class="panel stack">
        <h2>Encryption and sync policy</h2>
        <For each={layers()}>{layer => <p><strong>{layer.label}</strong> · {layer.detail}</p>}</For>
      </section>
    </Show>
    <Show when={!demo && !app.readonly}>
        <label class="check"><input type="checkbox" checked={!app.prefs().quiet}
          onChange={e => app.appearance({ ...app.prefs(), quiet: !e.currentTarget.checked })} />Reminders in this tab</label>
        <p>Reminders appear while this tab is visible and unlocked. Use a native app for alerts when the browser is closed.</p>
      </Show>
    </section>
    <Show when={!demo && !app.readonly} fallback={<p>Account and offline storage are unavailable in this mode.</p>}>
      <Show when={error()}><div id="sync-error" class="notice warning" role="alert">{error()}</div></Show>
      <Show when={connection()}>{info => <>
        <Account info={info()} control={control} pending={pending()} />
        <Show when={info().signed_in}><Sharing info={info()} control={control} pending={pending()}/></Show>
      </>}</Show>
      <Storage />
    </Show>
    <Show when={confirm()} keyed>{prompt => <Dialog title="Confirm change" narrow close={() => answer(false)}>
      <p>{prompt.label}</p>
      <div class="actions"><button data-initial onClick={() => answer(false)}>Cancel</button>
        <button class="primary" onClick={() => answer(true)}>Confirm</button>
      </div>
    </Dialog>}</Show>
  </section>;
}

function Storage() {
  const app = useWorkspace();
  const [estimate, setEstimate] = createSignal<StorageEstimate>();
  const [persistent, setPersistent] = createSignal(false);
  const [exported, setExported] = createSignal(false);
  const [erase, setErase] = createSignal("");
  const size = (bytes: number) => (bytes / 1024 ** 2).toLocaleString(undefined, { maximumFractionDigits: 1 }) + " MiB";
  const offline = document.documentElement.dataset["offline"] !== "unavailable";
  onSettled(() => {
    if (navigator.storage?.estimate) void navigator.storage.estimate().then(setEstimate).catch(app.fail);
    if (navigator.storage?.persisted) void navigator.storage.persisted().then(setPersistent).catch(app.fail);
  });
  async function persist(): Promise<void> {
    try {
      const accepted = await navigator.storage.persist();
      setPersistent(accepted);
      if (!accepted) app.say({ text: "The browser did not grant persistent storage. Keep encrypted exports." });
    } catch (reason) { app.fail(reason); }
  }
  async function backup(): Promise<void> {
    try {
      const blob = await app.client.call("backup", undefined);
      download(blob, "sillok-encrypted-" + today() + ".sillok");
      setExported(true);
    } catch (reason) { app.fail(reason); }
  }
  async function remove(): Promise<void> {
    try {
      await app.client.call("erase", erase());
      app.lock("", true);
    } catch (reason) {
      app.fail(reason);
      setExported(false);
      setErase("");
      void app.client.call("foreground", true).catch(app.fail);
    }
  }
  return <section class="panel stack">
    <h2>Offline storage</h2>
    <small>This vault grows as needed up to {vaultMiB} MiB before encryption. Browser storage quotas also apply. Export changes before clearing site data.</small>
    <Show when={!offline}><p role="alert">Offline application caching is unavailable.</p></Show>
    <Show when={estimate()}>{value => <p>Origin storage · {size(value().usage ?? 0)} of {size(value().quota ?? 0)}</p>}</Show>
    <Show when={persistent()} fallback={
      <Show when={!!navigator.storage?.persist}><button class="outline" onClick={() => void persist()}>Request persistent storage</button></Show>
    }><span class="tag"><Icon name={ShieldCheck}/>Persistent storage granted</span></Show>
    <p>Background push reports changes only. A closed tab cannot schedule private reminders. Pair a native app for alarms.</p>
    <div class="actions">
      <button onClick={() => void app.client.request("doctor", undefined)
        .then(() => app.say({ text: "Database integrity checked" })).catch(app.fail)}>Check integrity</button>
      <button class="primary" onClick={() => void backup()}><Icon name={Download}/>Export encrypted vault</button>
    </div>
    <details>
      <summary>Remove offline data</summary>
      <p>Sign out first to clear the server session. This removes the local encrypted vault, including unsent changes. Other devices and the service retain their copies.</p>
      <Show when={exported()} fallback={<small>Save a current encrypted export before continuing.</small>}>
        <label>After confirming the file is saved, type ERASE<input autocomplete="off" value={erase()} onInput={e => setErase(e.currentTarget.value)} /></label>
        <button class="danger" disabled={erase() !== "ERASE"} onClick={() => void remove()}>Remove local vault</button>
      </Show>
    </details>
  </section>;
}
