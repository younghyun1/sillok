import { createSignal, For, onSettled, Show } from "solid-js";
import { civil, displayClock, nowTime } from "./calendar.ts";
import type { Occasion } from "./model.ts";
import { Dialog, explain } from "./ui.tsx";
import { useWorkspace } from "./workspace.tsx";

type Bounds = { after: number; through: number; constrained: boolean };
function input(ms: number) {
  const date = new Date(ms);
  return civil(date) + "T" + nowTime(date);
}
function presets(bounds: Bounds) {
  const values = [];
  for (const minutes of [5, 10, 30]) {
    const at = bounds.after + minutes * 60_000;
    if (at >= bounds.through) {
      values.push({ at: bounds.through, title: "Until " + displayClock(bounds.through) });
      break;
    }
    values.push({ at, title: minutes + " min · " + displayClock(at) });
  }
  return values;
}

/** Never change the intended slot in response to a refresh while this dialog is visible. */
export function Snooze(props: { at: Occasion; close: () => void }) {
  const app = useWorkspace();
  const [range, setRange] = createSignal<Bounds>();
  const [date, setDate] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal("");
  onSettled(() => {
    let active = true;
    void app.client.request("snooze", props.at).then(value => {
      if (!active) return;
      const after = Date.parse(value.after);
      const through = Date.parse(value.through);
      setRange({ after, through, constrained: value.constrained });
      setDate(input(Math.min(after + 600_000, through)));
    }).catch(e => { if (active) setError(explain(e)); });
    return () => { active = false; };
  });

  async function save(at: number, custom = false) {
    const bounds = range();
    if (!bounds || busy()) return;
    if (!Number.isFinite(at) || at <= Math.max(bounds.after, Date.now()) || at > bounds.through ||
        (custom && input(at) !== date())) {
      setError("Choose a future local time in the displayed range.");
      return;
    }
    setBusy(true);
    if (await app.act(props.at, { type: "snooze", until: new Date(at).toISOString() })) props.close();
    else { setError("The reminder changed. Close this window and try again."); setBusy(false); }
  }

  return <Dialog narrow title="Snooze this reminder" close={props.close}>
    <div class="stack edit-body">
      <Show when={error()}>{message => <p role="alert">{message()}</p>}</Show>
      <Show when={range()} keyed fallback={!error() && <p>Checking the schedule…</p>}>{bounds => <>
        <p>{bounds.constrained ? "Longer delays stop at the next schedule boundary, " +
          new Date(bounds.through).toLocaleString() + "." : "Choose a time within one week."}</p>
        <div class="actions">
          <For each={presets(bounds)}>{preset =>
            <button disabled={busy()} onClick={() => void save(preset().at)}>{preset().title}</button>
          }</For>
        </div>
        <label>Custom time<input type="datetime-local" value={date()}
          min={input(bounds.after)} max={input(bounds.through)} onInput={e => setDate(e.currentTarget.value)} /></label>
        <button class="primary" disabled={busy()} onClick={() => void save(Date.parse(date()), true)}>Snooze until then</button>
      </>}</Show>
    </div>
  </Dialog>;
}
