import { createMemo, createSignal, Show } from "solid-js";
import type { ControlAction } from "./account.tsx";
import type { Connections, Kind } from "./model.ts";
import { approval } from "./pairing.tsx";
import { useWorkspace } from "./workspace.tsx";

/** Keep the code independent of the relay. The owner tells the recipient which archive it identifies. */
export function Invitations(props: { info: Connections; control: ControlAction; pending: boolean }) {
  const app = useWorkspace();
  const [proof, setProof] = createSignal("");
  const [name, setName] = createSignal("");
  const [kind, setKind] = createSignal<Kind | "">("");
  const [saving, setSaving] = createSignal(false);
  const match = createMemo(() => {
    const code = proof().trim();
    if (!code) return;
    return props.info.invitations.find(offer => approval(offer) === code);
  });
  const own = () => {
    const offer = match();
    return offer?.issuer.account === app.state().account && offer.role === "owner" && offer.history === "full";
  };
  const available = (slot: "personal" | "work") => props.info.empty.includes(app.state()[slot]);
  const destination = () => {
    if (!own()) return "shared";
    const selected = kind();
    if ((selected === "work" || selected === "personal") && !available(selected)) return "";
    return selected;
  };
  const change = (code: string) => {
    setProof(code);
    setKind("");
    setName("");
  };
  async function accept(): Promise<void> {
    const offer = match();
    const slot = destination();
    const title = name().trim();
    if (!offer || !title || !slot || props.pending || saving()) return;
    setSaving(true);
    try {
      const result = await props.control({ action: "accept", stream: offer.scope.stream, name: title,
        pin: offer.pin, issuer: offer.fingerprint, kind: slot },
      "Open “" + title + "” on this device and sync its encrypted history?");
      if (result) change("");
    } finally { setSaving(false); }
  }
  return <section class="panel stack" id="invitations">
    <div class="section-head"><h2>Invitations</h2><span>{props.info.invitations.length} pending</span></div>
    <p>Paste the verification code from the device that sent the invitation. Each archive has its own code. Its name stays private.</p>
    <label>Approval code<input value={proof()} maxlength={256} autocomplete="off" spellcheck={false}
      disabled={saving()} placeholder="sillok2/grant/…" onInput={e => change(e.currentTarget.value)} /></label>
    <Show when={match()} fallback={<Show when={proof().trim()}>
      <small role="status">No matching invitation. Choose Sync now and check that you copied the verification code for this browser.</small>
    </Show>}>{offer => <>
      <strong>Verified invitation · {offer().history === "full" ? "Full history" :
        offer().history === "current" ? "Current items and future changes" : "New items"} · {offer().role}</strong>
      <details><summary>Issuer fingerprint</summary><code>{offer().fingerprint}</code></details>
      <Show when={own()}>
        <label>Destination<select value={destination()} disabled={saving()} onChange={e => {
          const value = e.currentTarget.value as Kind | "";
          setKind(value);
          if (value === "work" || value === "personal") setName(value === "work" ? "Work" : "Personal");
          else if (name() === "Work" || name() === "Personal") setName("");
        }}>
          <option value="">Choose where to open it</option>
          <Show when={available("work")}><option value="work">Empty Work archive</option></Show>
          <Show when={available("personal")}><option value="personal">Empty Personal archive</option></Show>
          <option value="private">Separate private list</option>
          <option value="shared">Shared list</option>
        </select></label>
        <small>Match the archive on the sending device. Work history needs the Work slot. Sillok can correct a reversed pair when both slots are unused.</small>
      </Show>
      <label>Name on this device<input value={name()} disabled={saving()} maxlength={96} onInput={e => setName(e.currentTarget.value)} /></label>
      <button class="primary" disabled={!destination() || !name().trim() || props.pending || saving()} onClick={() => void accept()}>Accept</button>
    </>}</Show>
  </section>;
}
