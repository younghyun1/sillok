import { createMemo, createSignal, For, Show } from "solid-js";
import type { Inventory } from "./model.ts";
import type { ControlAction } from "./account.tsx";
import { useWorkspace } from "./workspace.tsx";

export function Devices(props: { control: ControlAction }) {
  const app = useWorkspace();
  const [inventory, setInventory] = createSignal<Inventory | undefined>(undefined);
  const blocked = createMemo(() => {
    const groups = new Map<string, string[]>();
    for (const hold of inventory()?.holds ?? []) {
      const group = groups.get(hold.stream);
      if (group) group.push(hold.device);
      else groups.set(hold.stream, [hold.device]);
    }
    return app.state().archives.flatMap(archive => {
      const devices = groups.get(archive.scope.stream);
      return devices ? [{ archive, devices }] : [];
    });
  });

  async function refresh(): Promise<void> {
    const result = await props.control({ action: "inventory" });
    if (result?.result === "inventory") setInventory(result.inventory);
  }
  async function revoke(device: string): Promise<void> {
    const result = await props.control({ action: "revoke", device },
      "Permanently revoke " + device + "? Uploads pause until each archive owner rotates their keys. Previously downloaded data stays readable.");
    if (result) { setInventory(undefined); await refresh(); }
  }
  async function retire(entry: ReturnType<typeof blocked>[number]): Promise<void> {
    const { archive, devices } = entry;
    const result = await props.control({ action: "retire", archive: archive.scope.archive, epoch: archive.scope.epoch, devices },
      "Rotate the key for " + archive.name + "? Verify these devices before removal. Unsent sealed edits may stay isolated. " + devices.join(", "));
    if (result) { setInventory(undefined); await refresh(); }
  }

  return <section class="panel stack">
    <div class="section-head"><h2>Account devices</h2>
      <button class="outline" onClick={() => void refresh()}>Refresh devices</button></div>
    <small>Verify again before changing access. Keep another owner device and a backup.</small>
    <For each={inventory()?.devices}>{row =>
      <div class="peer">
        <strong>{row.device === app.state().device ? "This browser" : "Registered"} · {new Date(row.created_ms).toLocaleString()}</strong>
        <small>{row.device}</small><code>{row.fingerprint}</code>
        <Show when={row.device !== app.state().device}>
          <button class="danger" onClick={() => void revoke(row.device)}>Revoke device</button>
        </Show>
      </div>
    }</For>
    <For each={blocked()}>{entry =>
      <div class="peer">
        <strong>{entry.archive.name} · Uploads paused · {entry.devices.length} revoked</strong>
        <Show when={entry.archive.role === "owner"} fallback={<small>An archive owner must rotate the key.</small>}>
          <button class="outline" onClick={() => void retire(entry)}>Review and rotate</button>
        </Show>
      </div>
    }</For>
  </section>;
}
