import { createSignal, For, onSettled, Show } from "solid-js";
import { useNavigate } from "@solidjs/router";
import { ExternalLink, RefreshCw } from "lucide";
import type { Connections, Control, Result } from "./model.ts";
import { explain, Icon } from "./ui.tsx";
import { useWorkspace } from "./workspace.tsx";
import { request } from "./worker/http.ts";

export type ControlAction = (action: Control, confirmation?: string) => Promise<Result | undefined>;

export function Account(props: { info: Connections; control: ControlAction; pending: boolean;
  show: (section: "invitations" | "device") => void }) {
  const app = useWorkspace();
  const navigate = useNavigate();
  const available = () => props.info.archives.filter(a => (a.service?.position ?? 0) > 0 &&
    (a.scope.archive === app.state().work || a.scope.archive === app.state().personal));
  function browse(archive: string): void {
    app.filter({ pane: "history", archive, text: "", category: null, view: null, parent: null, area: "summary" });
    void navigate("/");
  }
  const [invite, setInvite] = createSignal("");
  const [url, setUrl] = createSignal("");
  const [token, setToken] = createSignal("");
  const [pending, setPending] = createSignal(false);
  const [error, setError] = createSignal("");
  const [push, setPush] = createSignal(false);

  async function begin(): Promise<void> {
    if (!globalThis.BroadcastChannel) { setError(explain("private_channel")); return; }
    setPending(true);
    setError("");
    try {
      const response = await app.client.call("begin", invite().trim() || null);
      if (response.result !== "browser") throw new Error("invalid_request");
      const target = new URL(response.url);
      if (target.origin !== location.origin || target.username || target.password || target.pathname !== "/signin/" || target.search || !/^#[A-Za-z0-9_-]{43}$/.test(target.hash))
        throw new Error("invalid_request");
      setUrl(target.href);
    } catch (reason) { setError(explain(reason)); }
    finally { setPending(false); }
  }

  onSettled(() => {
    if (!globalThis.BroadcastChannel) return;
    const channel = new BroadcastChannel("sillok-account");
    channel.onmessage = (event: MessageEvent<unknown>) => {
      if (!url() || pending()) return;
      const data = event.data;
      if (!data || typeof data !== "object" || !("code" in data) || !("state" in data) ||
        typeof data.code !== "string" || typeof data.state !== "string" || new URL(url()).hash !== "#" + data.state ||
        !/^[A-Za-z0-9_-]{43}$/.test(data.code)) return;
      setPending(true);
      void app.client.call("exchange", { code: data.code, state: data.state, invite: invite().trim() || null })
        .then(() => { setUrl(""); setInvite(""); app.say({ text: "Signed in" }); app.reload(); })
        .catch(reason => setError(explain(reason))).finally(() => setPending(false));
    };
    if ("serviceWorker" in navigator && "PushManager" in window)
      void navigator.serviceWorker.getRegistration().then(r => r?.pushManager.getSubscription())
        .then(value => setPush(Boolean(value))).catch(() => setPush(false));
    return () => channel.close();
  });

  async function notifications(): Promise<void> {
    try {
      if (!push() && await Notification.requestPermission() !== "granted") throw new Error("permission");
      const worker = await navigator.serviceWorker.getRegistration();
      if (!worker) throw new Error("permission");
      if (push()) {
        if (await props.control({ action: "push", registration: null })) {
          await (await worker.pushManager.getSubscription())?.unsubscribe();
          setPush(false);
        }
        return;
      }
      const caps = JSON.parse(await request({ path: "push", method: "GET", limit: 2048, body: null })) as { web?: string };
      if (!caps.web) throw new Error("Web Push is disabled on this server.");
      const sub = await worker.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: caps.web });
      const result = await props.control({ action: "push", registration: { service: "browser", token: sub.endpoint } });
      if (!result) await sub.unsubscribe();
      else setPush(true);
    } catch (reason) { setError(explain(reason)); }
  }

  async function enroll(): Promise<void> {
    const result = await props.control({ action: "invite_account", subject: null },
      "Create a one-use enrollment code? Only the intended recipient should see it.");
    if (result?.result === "enrollment") setToken(result.token);
  }

  return <section class="panel stack">
    <div class="section-head"><h2>Account</h2><span>{location.host}</span></div>
    <Show when={props.info.signed_in} fallback={
      <p>Sign in to sync this browser. To open encrypted archives from another device, you’ll also need its approval.</p>
    }>
      <p>Signed in. Each archive needs a separate invitation. Verify again before sharing or accepting if you signed in over five minutes ago.</p>
      <button class="outline" onClick={() => props.show(props.info.invitations.length ? "invitations" : "device")}>
        {props.info.invitations.length ? "Review invitations (" + props.info.invitations.length + ")" : "Show this device’s code"}
      </button>
    </Show>
    <Show when={app.sync.progress()}>{data => <div class="stack">
      <label>Downloading changes · {app.sync.summary()}
        <progress value={data()[1]} max={Math.max(data()[2], 1)}></progress>
      </label>
      <small>Keep this tab open for faster sync. You can resume after unlocking.</small>
    </div>}</Show>
    <Show when={props.info.signed_in && !app.sync.progress()}>
      <For each={app.sync.paused()}>{archive =>
        <div class="notice warning stack" role="alert">
          <strong>{app.sync.name(archive.scope.archive)} · Sync paused</strong>
          <span>{(archive.service?.position ?? 0).toLocaleString()} changes saved on this device · {archive.queued} queued</span>
          <span>{explain(archive.error)}</span>
        </div>
      }</For>
    </Show>
    <Show when={props.info.signed_in && available().length > 0}>
      <div class="actions">
        <For each={available()}>{archive =>
          <button class="outline" onClick={() => browse(archive.scope.archive)}>
            View {app.sync.name(archive.scope.archive)} items
          </button>
        }</For>
      </div>
      <small>Includes completed tasks and items without a due date.</small>
    </Show>
    <small>This browser cannot verify hybrid TLS negotiation. Use a native client for strict transport.</small>
    <a class="outline external" href="/signin/" target="_blank" rel="noopener noreferrer">Manage sign-in and recovery<Icon name={ExternalLink}/></a>
    <Show when={props.info.signed_in}><div class="actions">
      <button class="outline" disabled={props.pending} onClick={() => void props.control({ action: "catch_up" })}><Icon name={RefreshCw}/>Sync now</button>
      <button onClick={() => void props.control({ action: "sign_out" }, "End this service session and lock this browser? Local data and queued changes stay here.")}>Sign out</button>
    </div></Show>
    <Show when={props.info.signed_in && !url()}>
      <button class="outline" onClick={() => void begin()} disabled={pending()}>Verify again</button>
    </Show>
    <Show when={!props.info.signed_in || app.session() === "sign_in_required" || url()}>
      <label>One-use enrollment code, if needed
        <input type="password" autocomplete="off" value={invite()} disabled={Boolean(url()) || pending()} maxlength={43} onInput={e => setInvite(e.currentTarget.value)} />
      </label>
      <Show when={url()} fallback={<button class="primary" disabled={pending()} onClick={() => void begin()}>Sign in to sync</button>}>
        <a href={url()} target="_blank" rel="noopener noreferrer" class="outline external">Continue at {new URL(url()).host}<Icon name={ExternalLink}/></a>
        <small>Return to this tab when you finish. Check the service address before continuing.</small>
        <button onClick={() => { setUrl(""); setInvite(""); }}>Cancel</button>
      </Show>
    </Show>
    <Show when={props.info.signed_in}>
      <label>Live updates<select value={props.info.quic ? "quic" : "sse"}
        onChange={e => void app.client.call("transport", e.currentTarget.value === "quic").then(app.reload).catch(app.fail)}>
        <option value="sse">Server-Sent Events · HTTP/2</option>
        <option value="quic" disabled={!("WebTransport" in window)}>WebTransport · HTTP/3 (experimental)</option>
      </select></label>
      <small>Encrypted changes always use HTTPS. Blocked UDP falls back to HTTP/2.</small>
      <Show when={props.info.quic && app.session() === "sse"}><small>QUIC unavailable. Live on HTTP/2.</small></Show>
      <Show when={"serviceWorker" in navigator && "PushManager" in window && "Notification" in window}>
        <button class="outline" onClick={() => void notifications()}>{push() ? "Disable" : "Enable"} generic Web Push</button>
      </Show>
      <details><summary>Invite a new account</summary>
        <div class="stack">
          <small>Service administrators can issue a single enrollment code. It does not grant any archive access.</small>
          <Show when={token()} fallback={<button class="outline" onClick={() => void enroll()}>Create code</button>}>
            <output class="secret">{token()}</output><button onClick={() => setToken("")}>Clear code</button>
          </Show>
        </div>
      </details>
    </Show>
    <Show when={error()}><p role="alert">{error()}</p></Show>
  </section>;
}
