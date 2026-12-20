import { createEffect, createSignal, For, Show } from "solid-js";
import { Bell, CalendarDays } from "lucide";
import { presets, type Draft, type Field, type Peer, type Preset, type Schedule } from "./model.ts";
import { useWorkspace } from "./workspace.tsx";
import { explain, Icon } from "./ui.tsx";
import { weekday } from "./calendar.ts";

type Toggle = "follow" | "last" | "clear_pauses" | "quiet" | "defer" | "strong" | "sensitive" | "enabled";

export function ScheduleFields(props: { draft: Draft; change: (value: Schedule) => void; shared: boolean }) {
  const app = useWorkspace();
  const current = () => props.draft.editor.schedule;
  const preset = () => current().preset;
  const is = (...list: Preset[]) => list.includes(preset());
  const text = (field: Field) => current().fields[field] ?? "";
  const [preview, setPreview] = createSignal<string[]>([]);
  const [peers, setPeers] = createSignal<Peer[]>([]);
  const [invalid, setInvalid] = createSignal("");
  const dirty = (value: Partial<Schedule>, alert = false) =>
    props.change({ ...current(), ...value, ...(alert ? { alerts_changed: true } : { changed: true }) });

  function select(next: Preset): void {
    const fields = { ...current().fields, Step: (["Local", "After", "Interval"] as Preset[]).includes(next) ? "60" : "1" };
    if (next === "Local") { fields.Times = "09:00"; fields.WindowEnd = "17:00"; }
    else if (next === "After" || next === "Interval" || next === "Once") fields.Times = text("Times").split(",")[0] ?? "";
    dirty({ preset: next, fields, days: next === "Weekly" && current().days === 127 ? 31 : current().days });
  }

  function set(name: Field, value: string): void {
    dirty({ fields: { ...current().fields, [name]: value } }, name === "QuietFrom" || name === "QuietUntil");
  }

  function Input(p: { name: Field; label: string; type?: "date" | "time" | "number" | "text"; hint?: string }) {
    return <label>{p.label}<input type={p.type ?? "text"} value={text(p.name)} placeholder={p.hint ?? ""}
      onInput={e => set(p.name, e.currentTarget.value)} /></label>;
  }
  function Check(p: { field: Toggle; label: string; alarm?: boolean }) {
    return <label class="check"><input type="checkbox" checked={current()[p.field]}
      onChange={e => dirty({ [p.field]: e.currentTarget.checked }, p.alarm)} />{p.label}</label>;
  }

  createEffect(() => ({ schedule: current(), archive: props.draft.editor.key.archive }), () => {
    let active = true;
    const pending = setTimeout(() => {
      void app.client.call("preview", props.draft).then(lines => {
        if (active) { setPreview(lines); setInvalid(""); }
      }).catch(error => { if (active) setInvalid(explain(error)); });
    }, 140);
    return () => { active = false; clearTimeout(pending); };
  });
  createEffect(() => props.shared ? props.draft.editor.key.archive : null, archive => {
    if (!archive) { setPeers([]); return; }
    let active = true;
    void app.client.request("members", archive).then(value => {
      if (active) setPeers(value.filter((p, i) => p.role !== "viewer" && i === value.findIndex(x => x.address.account === p.address.account)));
    }).catch(app.fail);
    return () => { active = false; };
  });

  return <section class="stack schedule">
    <h3><Icon name={CalendarDays} size={16}/> Schedule</h3>
    <div class="fields">
      <label>Repeat<select aria-label="Repeat" value={preset()} onChange={e => select(e.currentTarget.value as Preset)}>
        <For each={Object.entries(presets)}>{([key, name]) => <option value={key}>{name}</option>}</For>
      </select></label>
      <Input name="Start" label="Starts" type="date" />
      <Show when={is("Local", "Interval", "After", "Once")} fallback={
        <Input name="Times" label={is("DailyGoal", "WeeklyGoal") ? "Reminder times" : "Times"} hint="08:00, 12:00, 18:00" />
      }><Input name="Times" label="First time" type="time" /></Show>
      <Show when={!is("Once", "DailyGoal", "WeeklyGoal")}>
        <Input name="Step" label={is("Local", "Interval", "After") ? "Interval in minutes" : "Repeat every"} type="number" />
      </Show>
      <Show when={is("DailyGoal", "WeeklyGoal")}><Input name="Target" label="Check-ins per period" type="number" /></Show>
      <Show when={is("Interval")}><Input name="WindowStart" label="Limit to hours from" type="time" /></Show>
      <Show when={is("Interval", "Local")}><Input name="WindowEnd" label="Until" type="time" /></Show>
      <Show when={is("Monthly", "Yearly")}><Input name="MonthDay" label="Day of month" type="number" /></Show>
      <Show when={is("Yearly")}><Input name="Month" label="Month number" type="number" /></Show>
      <Show when={is("Weekly", "WeeklyGoal")}>
        <label>Week starts<select value={text("WeekStart")} onChange={e => set("WeekStart", e.currentTarget.value)}>
          <For each={[1, 2, 3, 4, 5, 6, 7]}>{n => <option value={n}>{weekday("2024-01-0" + n, "long")}</option>}</For>
        </select></label>
      </Show>
    </div>
    <Show when={is("Weekly", "Local")}>
      <div class="segments days" role="group" aria-label="Days of the week">
        <For each={[0, 1, 2, 3, 4, 5, 6]}>{i => <button type="button" aria-pressed={!!(current().days & (1 << i)) ? "true" : "false"}
          onClick={() => dirty({ days: current().days ^ (1 << i) })}>{weekday("2024-01-0" + (i + 1))}</button>}</For>
      </div>
    </Show>
    <Show when={is("Monthly", "Yearly")}><Check field="last" label="Use the last day for shorter months" /></Show>
    <details class="preview" open>
      <summary>Next seven days · {text("Zone")}</summary>
      <div aria-live="polite" class="preview-body">
        <Show when={invalid()} fallback={<For each={preview()}>{line => <span>{line}</span>}</For>}>
          <span role="alert">{invalid()}</span>
        </Show>
      </div>
    </details>
    <Show when={props.shared}>
      <label>Who checks in<select value={text("Assignee")} onChange={e => set("Assignee", e.currentTarget.value)}>
        <option value="anyone">Anyone · once for the list</option>
        <option value="each">Each member separately</option>
        <For each={peers()}>{peer => <option value={peer.address.account}>
          {peer.address.account === app.state().account ? "Me" : peer.address.account}
        </option>}</For>
      </select></label>
    </Show>
    <details><summary>Time zone, limits and pauses</summary>
      <div class="fields">
        <Input name="Zone" label="IANA time zone" hint="Europe/Paris" />
        <Show when={!props.shared && !is("Interval", "After")}><Check field="follow" label="Follow the designated device after confirmation" /></Show>
        <Input name="Through" label="Final date" type="date" />
        <Input name="Count" label="Occurrence limit" type="number" />
        <Input name="PauseFrom" label="Pause from" type="date" />
        <Input name="PauseUntil" label="Pause through" type="date" />
        <Check field="clear_pauses" label="Remove existing pauses" />
      </div>
    </details>
    <details><summary>Quantity and unit</summary>
      <div class="fields">
        <Input name="Unit" label="Unit" hint="mL" />
        <Input name="Amount" label="Amount per check-in" type="number" />
        <Input name="Scale" label="Decimal places" type="number" />
      </div>
      <small>Enter whole units at the selected scale. For example, 125 with two decimal places records 1.25.</small>
    </details>
    <h3><Icon name={Bell} size={16} />Reminders</h3>
    <Check field="enabled" label="Enable reminders on eligible devices" alarm />
    <Show when={current().enabled}>
      <div class="fields">
        <Check field="quiet" label="Use quiet hours" alarm />
        <Check field="sensitive" label="Always hide private details" alarm />
        <Show when={current().quiet}>
          <Input name="QuietFrom" label="Quiet from" type="time" />
          <Input name="QuietUntil" label="Until" type="time" />
          <Check field="defer" label="Defer to the end of quiet hours" alarm />
        </Show>
        <Check field="strong" label="Stronger alarms on supported devices" alarm />
      </div>
      <small>Use a native app to receive scheduled alarms when the browser is closed.</small>
    </Show>
  </section>;
}
