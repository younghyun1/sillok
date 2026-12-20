import { createMemo, createSignal, For, Show } from "solid-js";
import { Check, Clock3, Forward, X } from "lucide";
import { civil, displayClock, displayDay, today } from "./calendar.ts";
import type { Occasion, Tick } from "./model.ts";
import { Icon } from "./ui.tsx";
import { useWorkspace } from "./workspace.tsx";

function label(value: Occasion | null): string {
  if (!value) return "Activity";
  if (value.slot.paused) return "Paused";
  if (value.slot.skipped || value.outcome?.type === "skip") return "Skipped";
  if (value.outcome?.type === "done") return "Done";
  if (value.outcome?.type === "snooze") return "Snoozed";
  return value.slot.adjusted ? "Clock change" : "Planned";
}

function description(tick: Tick): string {
  const value = tick.planned;
  if (!value) return "";
  const outcome = value.outcome;
  const delayed = outcome?.type === "snooze";
  const at = delayed ? outcome.until : value.actual;
  const status = label(value);
  if (!at) return status;
  const day = civil(new Date(at));
  const prefix = day === civil(new Date(tick.when)) ? "" : displayDay(day) + " ";
  return (delayed ? "Snoozed until " : status + " at ") + prefix + displayClock(at);
}

export function Timeline(props: { close: () => void }) {
  const app = useWorkspace();
  const [showActivity, setActivity] = createSignal(false);
  const preview = () => app.query().pane === "upcoming";
  const activity = () => !preview() && showActivity();
  const [expanded, setExpanded] = createSignal<Tick>();
  const ticks = createMemo(() => (app.page()?.timeline ?? []).filter(tick =>
    activity() ? !tick.planned : !!tick.planned));
  const showDay = (tick: Tick, i: number) => {
    const prev = ticks()[i - 1];
    return preview() && (!prev || civil(new Date(prev.when)) !== civil(new Date(tick.when)));
  };
  const name = () => app.query().date === today() ? "Today" : displayDay(app.query().date);

  return <aside class="timeline" aria-label="Timeline">
    <div class="section-head"><h2>Timeline</h2><span>{preview() ? "Upcoming" : name()}</span>
      <button class="square rail-toggle" aria-label="Close timeline" onClick={() => props.close()}><Icon name={X}/></button>
    </div>
    <Show when={!preview()}>
      <div class="segments" role="group" aria-label="Timeline view">
        <button aria-pressed={!activity() ? "true" : "false"} onClick={() => setActivity(false)}>Planned</button>
        <button aria-pressed={activity() ? "true" : "false"} onClick={() => setActivity(true)}>Activity</button>
      </div>
    </Show>
    <ol class="ticks">
      <For each={ticks()} fallback={<li class="empty muted">
        <Icon name={Clock3} size={24} />{activity() ? "No changes on this day" : "No scheduled times"}
      </li>}>{(tick, i) => <li>
        <Show when={showDay(tick, i())}><h3>{displayDay(civil(new Date(tick.when)))}</h3></Show>
        <button class={["tick-item", { expanded: tick === expanded() }]} aria-expanded={tick.planned ? tick === expanded() ? "true" : "false" : undefined}
          onClick={() => tick.planned ? setExpanded(old => old === tick ? undefined : tick) : void app.open(tick.key)}>
          <time datetime={tick.when}>{displayClock(tick.when)}</time>
          <span class="tick-marker" data-status={label(tick.planned)} />
          <span>{tick.label}<Show when={tick.planned}><small>{description(tick)}</small></Show></span>
        </button>
        <Show when={expanded() === tick && tick.planned} keyed>{slot =>
          <div class="slot-actions" role="group" aria-label={tick.label + " · " + displayClock(tick.when)}>
            <button onClick={() => void app.open(tick.key)}>Details</button>
            <Show when={!app.readonly && slot.eligible && !slot.slot.skipped && !slot.slot.paused}>
              <Show when={slot.outcome?.type !== "done" && slot.outcome?.type !== "skip"}>
                <button onClick={() => void app.act(slot, { type: "done", amount: slot.amount })}><Icon name={Check} size={14} />Done</button>
                <button onClick={() => app.setSnooze(slot)}>Snooze…</button>
                <button onClick={() => void app.act(slot, { type: "skip" })}><Icon name={Forward} size={14} />Skip</button>
              </Show>
              <Show when={tick.can_undo}>
                <button onClick={() => void app.act(slot, { type: "undo" })}>Undo</button>
              </Show>
            </Show>
          </div>
        }</Show>
      </li>}</For>
    </ol>
    <Show when={app.page()?.condensed}><p class="muted">Partial timeline. Narrow the filter or open one day.</p></Show>
    <Show when={activity()}><button class="quiet" onClick={() => {
      props.close();
      app.filter({ pane: "journal" });
    }}>View day history</button></Show>
  </aside>;
}
