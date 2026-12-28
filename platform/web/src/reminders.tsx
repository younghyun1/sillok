import { chime, newReminder } from "./chime.ts";
import { createEffect, createSignal, For, onSettled } from "solid-js";
import { Bell, X } from "lucide";
import type { Local, Prompt } from "./messages.ts";
import { useWorkspace } from "./workspace.tsx";
import { Icon } from "./ui.tsx";

const labels = { done: "Recorded", skip: "Skipped once", dismiss: "Dismissed", snooze: "Snoozed" };
const time = new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit" });

/** One deadline per visible tab. Resuming always reconciles missed slots before displaying one. */
export function Reminders() {
  const app = useWorkspace();
  let delivered = new Set<string>();
  const [alerts, setAlerts] = createSignal<Prompt[]>([]);
  const [visible, setVisible] = createSignal(!document.hidden);
  const [retry, setRetry] = createSignal(0);
  const [saving, setSaving] = createSignal(false);

  async function act(handle: string, click: Local["click"][0]["click"]): Promise<void> {
    if (saving()) return;
    setSaving(true);
    const ok = await app.mutate(() => app.client.request("click", { handle, click }), { text: labels[click] });
    setSaving(false);
    if (!ok) setRetry(n => n + 1);
  }

  onSettled(() => {
    const visibility = () => setVisible(!document.hidden);
    document.addEventListener("visibilitychange", visibility);
    return () => document.removeEventListener("visibilitychange", visibility);
  });

  createEffect(() => [app.refresh(), visible(), retry()], () => {
    if (!visible()) { setAlerts([]); return; }
    let timer: ReturnType<typeof setTimeout> | undefined;
    let current = true;
    async function arm(): Promise<void> {
      try {
        const { alerts, wake } = await app.client.call("alerts", undefined);
        if (!current || document.hidden) return;
        if (newReminder(delivered, alerts)) chime();
        delivered = new Set(alerts.map(alert => alert.handle));
        setAlerts(alerts);
        if (wake !== null) timer = setTimeout(() => void arm(), Math.min(2147483647, Math.max(250, wake - Date.now())));
      } catch (error) {
        if (current) { setAlerts([]); app.fail(error); }
      }
    }
    void arm();
    return () => { current = false; clearTimeout(timer); };
  });

  return <div aria-live="polite" aria-relevant="additions">
    <For each={alerts()} keyed={a => a.handle}>{entry => <div class="notice">
      <Icon name={Bell} size={16} />
      <strong class="ellipsis">{entry().title ?? "Private reminder"}</strong>
      <span>{time.format(entry().fire)}</span>
      <div class="push" />
      <button disabled={saving()} onClick={() => void act(entry().handle, "done")}>Done</button>
      <button disabled={saving()} onClick={() => void act(entry().handle, "snooze")}>Snooze</button>
      <button disabled={saving()} onClick={() => void act(entry().handle, "skip")}>Skip</button>
      <button disabled={saving()} class="square" aria-label="Dismiss reminder" onClick={() => void act(entry().handle, "dismiss")}><Icon name={X} size={16} /></button>
    </div>}</For>
  </div>;
}
