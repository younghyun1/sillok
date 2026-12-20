import { createSignal, Match, Show, Switch } from "solid-js";
import { ArrowRight, KeyRound } from "lucide";
import { Icon } from "../ui.tsx";
import { type Start } from "./api.ts";
import { useFlow } from "./flow.ts";
import { Name, Otp, Passkey, Password, RecoveryCode, field } from "./fields.tsx";

function Recover(props: { back: () => void }) {
  const app = useFlow();
  const [two, setTwo] = createSignal(false);

  function submit(form: HTMLFormElement): void {
    const values = new FormData(form);
    const first = field(values, "first");
    const second = two() ? field(values, "second") : null;
    const clean = (s: string) => s.toUpperCase().replace(/[\s-]/g, "");
    if (second && clean(first) === clean(second)) {
      app.setError("Use two different recovery codes.");
      return;
    }
    const password = two() ? null : field(values, "password");
    form.reset();
    void app.send({ action: "recover", name: field(values, "name"), password, first, second });
  }

  return <>
    <h1>Recover your account</h1>
    <p>Use one recovery code with your password, or two different codes. This replaces all sign-in methods and ends all service sessions. Your vault still needs its own key.</p>
    <form onSubmit={event => { event.preventDefault(); submit(event.currentTarget); }}>
      <Name/>
      <Show when={!two()}><Password/></Show>
      <RecoveryCode name="first" text="Recovery code"/>
      <Show when={two()}><RecoveryCode name="second" text="Second recovery code"/></Show>
      <button type="button" class="link" onClick={() => { app.setError(""); setTwo(!two()); }}>
        {two() ? "I know my password" : "Use two codes instead"}
      </button>
      <small>Verified codes are spent immediately, even if you leave before finishing setup.</small>
      <button class="primary" type="submit">Verify recovery</button>
      <button type="button" onClick={props.back}>Back to sign-in</button>
    </form>
  </>;
}

export function Login(props: { start: Start }) {
  const app = useFlow();
  const [method, choose] = createSignal<"passkey" | "password" | "recover">(app.keys() ? "passkey" : "password");
  const settings = () => props.start.target === null;
  const device = () => props.start.target === "web" ? "this browser" : `the ${props.start.target} app`;
  const back = () => { app.setError(""); choose(app.keys() ? "passkey" : "password"); };

  function submit(form: HTMLFormElement): void {
    const values = new FormData(form);
    const state = app.state();
    const name = field(values, "name");
    if (props.start.enroll && state) {
      void app.send({ action: "enroll", state, name });
    } else if (method() === "passkey") {
      void app.send({ action: "discover", name: settings() ? name : null, state });
    } else {
      const password = field(values, "password");
      const otp = field(values, "otp");
      form.reset();
      void app.send({ action: "password", state, name, password, otp });
    }
  }

  return <Switch>
    <Match when={props.start.enroll}>
      <h1>Create your account</h1>
      <p>Choose a name for syncing with {device()}. Your vault stays encrypted separately.</p>
      <form onSubmit={event => { event.preventDefault(); submit(event.currentTarget); }}>
        <Name/>
        <small>Use 3 to 48 letters or digits. Periods, hyphens and underscores are allowed after the first character. Case does not matter.</small>
        <button type="submit" class="primary">Continue<Icon name={ArrowRight}/></button>
      </form>
    </Match>
    <Match when={method() === "recover"}><Recover back={back}/></Match>
    <Match when={true}>
      <h1>{settings() ? "Account security" : "Sign in to Sillok"}</h1>
      <p>{settings() ? "Verify your identity to manage sign-in methods and recovery codes."
        : `Continue only if you started this request in ${device()} on this device.`}</p>
      <form onSubmit={event => { event.preventDefault(); submit(event.currentTarget); }}>
        <Show when={settings() || method() === "password"}><Name/></Show>
        <Show when={method() === "password"} fallback={<Passkey/>}>
          <Password/><Otp/>
          <small>Use your service password. Your vault password belongs in the local app.</small>
          <button type="submit" class="primary">Sign in<Icon name={ArrowRight}/></button>
        </Show>
      </form>
      <Show when={app.keys()}>
        <button class="outline" onClick={() => choose(method() === "passkey" ? "password" : "passkey")}>
          <Icon name={KeyRound}/>{method() === "passkey" ? "Use password and code" : "Use a passkey instead"}
        </button>
      </Show>
      <Show when={settings()} fallback={<a class="link" href="/signin/" target="_blank" rel="noopener noreferrer">Manage or recover account</a>}>
        <button class="link" onClick={() => choose("recover")}>Recover account</button>
      </Show>
    </Match>
  </Switch>;
}
