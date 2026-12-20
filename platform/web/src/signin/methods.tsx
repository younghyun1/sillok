import { createSignal, For, Show } from "solid-js";
import { KeyRound } from "lucide";
import { Icon } from "../ui.tsx";
import type { Action, Inventory, Methods } from "./api.ts";
import { useFlow } from "./flow.ts";
import { field, Passkey } from "./fields.tsx";

function PasswordForm(props: { ticket: string; back: () => void; replacing: boolean }) {
  const app = useFlow();
  function choose(form: HTMLFormElement): void {
    const values = new FormData(form);
    const password = field(values, "password");
    if (password !== field(values, "confirm")) {
      app.setError("The passwords don’t match. Enter the same password twice.");
      return;
    }
    if ([...password.normalize("NFC")].length < 15 || new TextEncoder().encode(password).byteLength > 1024) {
      app.setError("Use at least 15 characters, up to 1,024 bytes.");
      return;
    }
    form.reset();
    void app.send({ action: "set_password", ticket: props.ticket, password });
  }
  return <>
    <h1>{props.replacing ? "Replace password and code" : "Create a password"}</h1>
    <p>Choose a unique account password with at least 15 characters. Keep it separate from your vault password. You’ll pair an authenticator next.</p>
    <form onSubmit={event => { event.preventDefault(); choose(event.currentTarget); }}>
      <label>New account password<input type="password" name="password" autocomplete="new-password" required minlength={15} maxlength={1024}/></label>
      <label>Confirm password<input type="password" name="confirm" autocomplete="new-password" required minlength={15} maxlength={1024}/></label>
      <button class="primary" type="submit">Pair authenticator</button>
      <button type="button" onClick={props.back}>Back</button>
    </form>
  </>;
}

function Existing(props: { methods: Inventory; ticket: string }) {
  const app = useFlow();
  const many = () => props.methods.keys.length + Number(props.methods.password) > 1;
  const date = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short" });
  function change(action: Action, message: string): void {
    if (confirm(message + " All service sessions will end. Local vault data will stay on each device."))
      void app.send(action);
  }

  return <>
    <div class="factors">
      <h2>Sign-in methods</h2>
      <For each={props.methods.keys}>{([id, created]) =>
        <div><span>Passkey · {id.slice(-6)}<small>Added {date.format(new Date(created))}</small></span>
          <button disabled={!many()} class="danger"
            onClick={() => change({ action: "remove_passkey", ticket: props.ticket, id }, "Remove this passkey?")}>Remove</button></div>
      }</For>
      <Show when={props.methods.password}>
        <div><span>Password and code</span><button disabled={!many()} class="danger"
          onClick={() => change({ action: "disable_password", ticket: props.ticket }, "Disable password and authenticator sign-in?")}>Disable</button></div>
      </Show>
      <Show when={!many()}><small>Keep at least one sign-in method.</small></Show>
    </div>
    <button class="outline" onClick={() => change({ action: "rotate_codes", ticket: props.ticket },
      "Replace your recovery codes? The old codes will stop working after you confirm the new set.")}>Replace recovery codes</button>
    <button class="danger" onClick={() => change({ action: "sign_out_all", ticket: props.ticket },
      "Sign out every device?")}>Sign out all devices</button>
  </>;
}

export function SelectMethod(props: { data: Methods }) {
  const app = useFlow();
  const [password, setPassword] = createSignal(false);
  const replacing = () => props.data.methods?.password ?? false;
  return <Show when={!password()} fallback={<PasswordForm replacing={replacing()} ticket={props.data.ticket}
    back={() => { app.setError(""); setPassword(false); }}/>}>
    <h1>{props.data.mode === "settings" ? "Account security" : props.data.mode === "reset" ? "Set up a new sign-in" : "Choose how to sign in"}</h1>
    <p>{props.data.mode === "settings" ? "Each change signs out all devices. Sign in again to make another change."
      : "Use a passkey with device verification, or a password with a six-digit authenticator code."}</p>
    <Show when={app.keys() && (props.data.methods?.keys.length ?? 0) < 8}>
      <Passkey add click={() => void app.send({ action: "add_passkey", ticket: props.data.ticket })}/>
    </Show>
    <button class={app.keys() ? "outline" : "primary"} onClick={() => setPassword(true)}>
      <Icon name={KeyRound}/>{replacing() ? "Replace password and code" : "Set password and code"}
    </button>
    <Show when={!app.keys()}><small>Passkeys are unavailable for this browser or service address.</small></Show>
    <Show when={props.data.methods}>{value => <Existing methods={value()} ticket={props.data.ticket}/>}</Show>
  </Show>;
}
