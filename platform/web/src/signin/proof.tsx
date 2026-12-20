import { For } from "solid-js";
import { Printer } from "lucide";
import { Icon } from "../ui.tsx";
import type { Codes, Pair } from "./api.ts";
import { Otp, RecoveryCode, field } from "./fields.tsx";
import { useFlow } from "./flow.ts";

/** A four-module quiet zone keeps the matrix readable in dark mode. Nothing leaves the page. */
function draw(canvas: HTMLCanvasElement, pair: Pair): void {
  const side = pair.width + 8;
  canvas.width = side;
  canvas.height = side;
  const surface = canvas.getContext("2d");
  if (!surface) { canvas.hidden = true; return; }
  surface.fillStyle = "#fff";
  surface.fillRect(0, 0, side, side);
  surface.fillStyle = "#000";
  for (let i = 0; i < pair.pixels.length; i++)
    if (pair.pixels[i] === "1") surface.fillRect(i % pair.width + 4, Math.floor(i / pair.width) + 4, 1, 1);
}

export function Authenticator(props: { data: Pair }) {
  const app = useFlow();
  return <>
    <h1>Pair your authenticator</h1>
    <p>Scan this QR code with an authenticator that supports SHA-256. Keep the setup key private.</p>
    <canvas class="matrix" role="img" aria-label="Authenticator setup QR code" ref={canvas => draw(canvas, props.data)}/>
    <details>
      <summary>Enter a setup key manually</summary>
      <output class="pairing" aria-label="Setup key">{props.data.key}</output>
      <small>Use time-based codes with SHA-256, six digits and a 30-second interval.</small>
    </details>
    <form onSubmit={event => {
      event.preventDefault();
      const otp = field(new FormData(event.currentTarget), "otp");
      event.currentTarget.reset();
      void app.send({ action: "verify_otp", ticket: props.data.ticket, otp });
    }}>
      <Otp/>
      <button type="submit" class="primary">Verify code</button>
    </form>
  </>;
}

export function Backup(props: { data: Codes }) {
  const app = useFlow();
  function finish(form: HTMLFormElement): void {
    const proof = field(new FormData(form), "proof").toUpperCase().replace(/[\s-]/g, "");
    if (proof !== props.data.codes.at(-1)) {
      app.setError("Check the last code in your saved copy.");
      return;
    }
    form.reset();
    void app.send({ action: "save_codes", ticket: props.data.ticket, proof });
  }

  return <section class="backup">
    <h1>Save your recovery codes</h1>
    <p>Keep these one-use codes somewhere safe. Account recovery takes two codes or one code with your password. Keep your vault recovery kit separately.</p>
    <ol aria-label="Account recovery codes">
      <For each={props.data.codes}>{code => <li><code>{code}</code></li>}</For>
    </ol>
    <button class="link" onClick={() => window.print()}><Icon name={Printer}/>Print a copy</button>
    <form onSubmit={event => { event.preventDefault(); finish(event.currentTarget); }}>
      <RecoveryCode text="Last recovery code" name="proof"/>
      <button type="submit" class="primary">Finish setup</button>
    </form>
  </section>;
}
