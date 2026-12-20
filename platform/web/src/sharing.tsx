import { createEffect, createMemo, createSignal, For, Show } from "solid-js";
import type { Access, Archive, Connections, Kind, Offer, Peer, Role } from "./model.ts";
import { Devices } from "./devices.tsx";
import type { ControlAction } from "./account.tsx";
import { approval, Pairing, recipient } from "./pairing.tsx";
import { useWorkspace } from "./workspace.tsx";

type Props = { info: Connections; control: ControlAction };
const permission: Record<Access, string> = {
  current: "Current items and future changes", full: "Full history", new: "New items in a separate list",
};

export function Sharing(props: Props) {
  const app = useWorkspace();
  const [selected, setSelected] = createSignal(app.state().personal);
  const [peers, setPeers] = createSignal<Peer[]>([]);
  const archive = createMemo(() => app.state().archives.find(a => a.scope.archive === selected()));
  const dest = () => props.info.archives.find(a => a.scope.archive === selected());
  const code = () => ["sillok2", "device", app.state().account, app.state().device, props.info.fingerprint].join("/");

  createEffect(() => ({ key: selected(), epoch: dest()?.scope.epoch, service: !!dest()?.service }), value => {
    let active = true;
    if (!value.service) { setPeers([]); return; }
    void app.client.request("members", value.key).then(result => { if (active) setPeers(result); }).catch(app.fail);
    return () => { active = false; };
  });

  return <>
    <section class="panel stack">
      <h2>This device</h2>
      <small>Give this public code to an archive owner in person or through another trusted channel.</small>
      <Pairing value={code()} />
    </section>
    <Devices control={props.control}/>
    <Show when={props.info.invitations.length}>
      <section class="panel stack">
        <h2>Invitations</h2>
        <For each={props.info.invitations} keyed={offer => offer.id}>{offer =>
          <Accept offer={offer()} control={props.control}/>}</For>
      </section>
    </Show>
    <section class="panel stack">
      <h2>Archives and access</h2>
      <label>Archive<select value={selected()} onChange={e => setSelected(e.currentTarget.value)}>
        <For each={app.state().archives}>{a => <option value={a.scope.archive}>{a.name} · {a.kind}</option>}</For>
      </select></label>
      <Show when={dest()?.service} fallback={
        <button class="outline" disabled={archive()?.role !== "owner"} onClick={() => void props.control(
          { action: "publish", archive: selected() },
          "Publish the encrypted history of " + archive()?.name + "? The service sees identifiers, timing and sizes."
        )}>Publish encrypted archive</button>
      }>
        <Show when={dest()}>{d => <div class="sync-info">
          <span>{d().queued} queued · {d().applied} of {d().devices} devices applied through {d().acknowledged}</span>
          <Show when={d().isolated}><p role="alert">{d().isolated} changes isolated by access changes. Export before removing this device.</p></Show>
          <Show when={d().error}><p role="alert">Sync held. Verify the current membership before continuing.</p></Show>
        </div>}</Show>
        <details><summary>{peers().length} devices</summary>
          <For each={peers()}>{peer => <div class="peer">
            <div class="stack"><strong>{peer.address.device === app.state().device ? "This device" : peer.address.device} · {peer.role}</strong>
              <code>{peer.fingerprint}</code></div>
            <Show when={peer.address.device !== app.state().device}>
              <Show when={archive()?.role === "owner"}>
                <button class="danger" onClick={() => void props.control(
                  { action: "remove", archive: selected(), address: peer.address },
                  "Remove this device and rotate keys? Its downloaded copies remain readable."
                )}>Remove</button>
              </Show>
              <Show when={peer.address.account === app.state().account}>
                <button class="danger" onClick={() => void props.control({ action: "revoke", device: peer.address.device },
                  "Revoke this device for the whole account? Rotate keys in every affected archive separately."
                )}>Revoke</button>
              </Show>
            </Show>
          </div>}</For>
          <Show when={archive()?.role === "owner" && archive()?.kind === "shared"}>
            <For each={peers().filter((p, i, list) => p.address.account !== app.state().account &&
              list.findIndex(m => m.address.account === p.address.account) === i)}>{p =>
                <RolePicker account={p.address.account} members={peers().filter(m => m.address.account === p.address.account)}
                  archive={archive()} role={p.role} control={props.control} />
            }</For>
          </Show>
        </details>
        <Show when={archive()?.role === "owner" && selected()} keyed>{id =>
          <Show when={archive()}>{current => <>
            <Invite archive={current()} control={props.control} info={props.info} />
            <button onClick={() => void props.control({ action: "rotate", archive: id },
              "Rotate keys for the current membership? This does not revoke earlier access."
            )}>Rotate archive keys</button>
          </>}</Show>
        }</Show>
      </Show>
    </section>
  </>;
}

const roles: Role[] = ["viewer", "participant", "editor", "owner"];

function RolePicker(props: { account: string; members: Peer[]; archive?: Archive | undefined; role: Role; control: ControlAction }) {
  const full = () => props.members.every(peer => peer.since === 1);
  function change(role: Role, transfer: boolean): void {
    const current = props.archive;
    if (!current || role === props.role && !transfer) return;
    const text = transfer ? "Transfer ownership to " + props.account + "? Your account becomes an editor." :
      "Set " + props.account + " to " + role + " on every device? History access stays the same.";
    void props.control({ action: "access", archive: current.scope.archive, account: props.account,
      epoch: current.scope.epoch, role, transfer }, text + " This rotates the archive key.");
  }
  return <div class="peer">
    <label>Account · {props.members.length} devices<code>{props.account}</code>
      <select value={props.role} onChange={e => {
        const role = e.currentTarget.value as Role;
        e.currentTarget.value = props.role;
        change(role, false);
      }}>
        <For each={roles}>{role => <option value={role} disabled={role === "owner" && !full()}>{role}</option>}</For>
      </select>
    </label>
    <Show when={full()} fallback={<small>Ownership requires full history on every device.</small>}>
      <button class="danger" onClick={() => change("owner", true)}>Transfer ownership</button>
    </Show>
  </div>;
}

function Invite(props: Props & { archive: Archive }) {
  const app = useWorkspace();
  const [pair, setPair] = createSignal("");
  const [verified, setVerified] = createSignal("");
  const [role, setRole] = createSignal<Role>("participant");
  const [history, setHistory] = createSignal<Access>("current");
  const [grant, setGrant] = createSignal("");
  const [error, setError] = createSignal("");
  const shared = () => props.archive.kind === "shared";

  async function check(): Promise<void> {
    setError("");
    const device = recipient(pair());
    if (!device || !shared() && device.address.account !== app.state().account) {
      setError("Use a valid public code. Private archives require a device on this account.");
      return;
    }
    const result = await props.control({ action: "contact", address: device.address });
    if (result?.result === "contact" && result.fingerprint === device.fingerprint) setVerified(device.fingerprint);
    else setError("The service identity does not match the provided code.");
  }

  async function share(): Promise<void> {
    const device = recipient(pair());
    if (!device || device.fingerprint !== verified()) return;
    const access = shared() ? history() : "full";
    const response = await props.control({ action: "invite", ...device, role: shared() ? role() : "owner",
      history: access, archive: props.archive.scope.archive },
    "Grant " + permission[access].toLowerCase() + " to device " + device.address.device + "? This history cannot be recalled.");
    if (response?.result !== "published") return;
    setGrant(["sillok2", "grant", response.scope.stream, props.info.fingerprint, response.pin].join("/"));
    setVerified("");
    setPair("");
  }

  return <details>
    <summary>Grant access to a device</summary>
    <div class="stack">
      <label>Recipient code<input maxlength={256} autocomplete="off" value={pair()}
        onInput={e => { setPair(e.currentTarget.value); setVerified(""); setGrant(""); }} /></label>
      <Show when={shared()} fallback={<small>Private archives require owner access with full history for your own devices.</small>}>
        <div class="fields">
          <label>Role<select value={role()} onChange={e => setRole(e.currentTarget.value as Role)}>
            <option value="viewer">View</option><option value="participant">Check in</option><option value="editor">Edit</option>
            <option value="owner">Owner</option>
          </select></label>
          <label>History<select value={history()} onChange={e => setHistory(e.currentTarget.value as Access)}>
            <For each={Object.entries(permission)}>{([value, label]) => <option value={value}>{label}</option>}</For>
          </select></label>
        </div>
      </Show>
      <Show when={error()}><p role="alert">{error()}</p></Show>
      <Show when={verified()} fallback={<button class="outline" disabled={!pair()} onClick={() => void check()}>Verify identity</button>}>
        <small>Compare the fingerprint with the recipient before granting access.</small><code>{verified()}</code>
        <Show when={shared() && role() === "owner" && history() === "current"}>
          <small>Owners need full history or a new empty list.</small>
        </Show>
        <button class="primary" disabled={shared() && role() === "owner" && history() === "current"} onClick={() => void share()}>Grant access</button>
      </Show>
      <Show when={grant()}><p>Give the recipient this approval code through another channel.</p><Pairing value={grant()}/></Show>
    </div>
  </details>;
}

function Accept(props: { offer: Offer; control: ControlAction }) {
  const app = useWorkspace();
  const [proof, setProof] = createSignal("");
  const [name, setName] = createSignal("");
  const [kind, setKind] = createSignal<Kind>("shared");
  const privateOffer = () => props.offer.issuer.account === app.state().account &&
    props.offer.role === "owner" && props.offer.history === "full";
  return <div class="stack">
    <strong>{permission[props.offer.history]} · {props.offer.role}</strong>
    <small>Compare the issuer fingerprint and paste their independent approval code.</small>
    <code>{props.offer.fingerprint}</code>
    <label>Approval code<input value={proof()} maxlength={256} onInput={e => setProof(e.currentTarget.value)} /></label>
    <label>Name on this device<input value={name()} maxlength={96} onInput={e => setName(e.currentTarget.value)} /></label>
    <Show when={privateOffer()}><label>Destination<select value={kind()} onChange={e => setKind(e.currentTarget.value as Kind)}>
      <option value="shared">Shared</option><option value="private">Separate private list</option>
      <option value="personal">Empty Personal archive</option><option value="work">Empty Work archive</option>
    </select></label></Show>
    <button class="primary" disabled={!name().trim() || proof().trim() !== approval(props.offer)} onClick={() =>
      void props.control({ action: "accept", stream: props.offer.scope.stream, name: name().trim(),
        pin: props.offer.pin, issuer: props.offer.fingerprint, kind: privateOffer() ? kind() : "shared" },
      "Accept this membership and open the verified encrypted history?")}>Accept</button>
  </div>;
}
