import { render } from "@solidjs/web";
import { onSettled, Show } from "solid-js";
import { LockKeyhole } from "lucide";
import { Icon } from "../ui.tsx";
import { Context, createFlow, useFlow } from "./flow.ts";
import { Login } from "./login.tsx";
import { SelectMethod } from "./methods.tsx";
import { Authenticator, Backup } from "./proof.tsx";
import logo from "../../../../assets/brand/sillok-192.png";
import "../styles/base.css";
import "../styles/signin.css";

const flow = createFlow(location.hash);
history.replaceState(null, "", "/signin/");
document.documentElement.dataset["theme"] = "system";

function Account() {
  const app = useFlow();
  onSettled(() => {
    window.addEventListener("pagehide", app.close);
    app.start();
    return () => window.removeEventListener("pagehide", app.close);
  });

  return <main>
    <header><img src={logo} alt="" width={46} height={46}/>Sillok</header>
    <fieldset disabled={app.busy()} aria-busy={app.busy() ? "true" : "false"}>
      <div class="step" aria-live="polite">
        <Show keyed when={app.page()} fallback={<p role="status">Checking your request…</p>}>{page => {
          switch (page.step) {
            case "start": return <Login start={page}/>;
            case "methods": return <SelectMethod data={page}/>;
            case "pair": return <Authenticator data={page}/>;
            case "codes": return <Backup data={page}/>;
            case "return": return <>
              <h1>Sign-in approved</h1><p>Finish signing in on this device.</p>
              <button class="primary" onClick={() => location.replace(page.url)}>Return to Sillok</button>
            </>;
            case "sent": return <><h1>Approval sent</h1><p>Return to your original Sillok tab to confirm sign-in.</p></>;
            case "changed": return <>
              <h1>Security updated</h1><p>All service sessions have ended. Sign in again on the devices you trust.</p>
              <a class="link" href="/signin/">Manage account</a>
            </>;
            case "failed": return <>
              <h1>Couldn’t continue</h1><p role="alert">{app.error()}</p>
              <button class="primary" onClick={app.start}>Start again</button>
            </>;
            case "expired": return <><h1>Request closed</h1><p>Start a new sign-in from Sillok or open account security.</p>
              <a class="link" href="/signin/">Account security</a></>;
          }
        }}</Show>
        <Show when={app.error() && app.page()?.step !== "failed"}><p role="alert">{app.error()}</p></Show>
      </div>
    </fieldset>
    <footer><Icon name={LockKeyhole} size={15}/><span>{location.host}</span>
      <Show when={["start", "methods", "pair", "codes"].includes(app.page()?.step ?? "")}>
        <button class="quiet" onClick={app.close}>Cancel</button>
      </Show>
    </footer>
  </main>;
}

const root = document.getElementById("account");
if (root) render(() => <Context value={flow}><Account/></Context>, root);
