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

export function Timeline(props: { close: () => void }) {
  const app = useWorkspace();
  const [activity, setActivity] = createSignal(false);
  const [expanded, setExpanded] = createSignal<Tick>();
  const ticks = createMemo(() => (app.page()?.timeline ?? []).filter(tick =>
    activity() ? !tick.planned : !!tick.planned));
  const preview = () => app.query().pane === "upcoming";
  const showDay = (tick: Tick, i: number) => {
    const prev = ticks()[i - 1];
    return preview() && (!prev || civil(new Date(prev.when)) !== civil(new Date(tick.when)));
  };
  const amount = (tick: Tick) => app.page()?.items.find(row => row.key.item === tick.key.item &&
    row.key.archive === tick.key.archive)?.amount ?? 1;
  const name = () => app.query().date === today() ? "Today" : displayDay(app.query().date);

  return <aside class="timeline" aria-label="Timeline">
    <div class="section-head"><h2>Timeline</h2><span>{preview() ? "Upcoming" : name()}</span>
      <button class="square rail-toggle" aria-label="Close timeline" onClick={() => props.close()}><Icon name={X}/></button>
    </div>
    <Show when={!preview()}>
      <div class="segments">
        <button aria-pressed={!activity() ? "true" : "false"} onClick={() => setActivity(false)}>Planned</button>
        <button aria-pressed={activity() ? "true" : "false"} onClick={() => setActivity(true)}>Activity</button>
      </div>
    </Show>
    <ol class="ticks">
      <For each={ticks()} fallback={<li class="empty muted">
        <Icon name={Clock3} size={24} />{activity() ? "No changes on this day" : "No scheduled times"}
      </li>}>{(tick, i) => <li>
        <Show when={showDay(tick, i())}><h3>{displayDay(civil(new Date(tick.when)))}</h3></Show>
        <button class={["tick-item", { expanded: tick === expanded() }]} aria-expanded={tick === expanded() ? "true" : "false"}
          onClick={() => tick.planned ? setExpanded(old => old === tick ? undefined : tick) : void app.open(tick.key)}>
          <time datetime={tick.when}>{displayClock(tick.when)}</time>
          <span class="tick-marker" data-status={label(tick.planned)} />
          <span>{tick.label}<small>{label(tick.planned)}
            <Show when={tick.planned?.actual} keyed>{at => " · " + displayClock(at)}</Show>
          </small></span>
        </button>
        <Show when={expanded() === tick && tick.planned} keyed>{slot =>
          <div class="slot-actions">
            <button onClick={() => void app.open(tick.key)}>Details</button>
            <Show when={!app.readonly && slot.eligible && !slot.slot.skipped && !slot.slot.paused}>
              <Show when={slot.outcome?.type === "done" || slot.outcome?.type === "skip"} fallback={<>
                <button onClick={() => void app.act(slot, { type: "done", amount: amount(tick) })}><Icon name={Check} size={14} />Done</button>
                <button onClick={() => app.setSnooze(slot)}>Snooze…</button>
                <button onClick={() => void app.act(slot, { type: "skip" })}><Icon name={Forward} size={14} />Skip</button>
              </>}>
                <Show when={slot.actor === app.state().account}>
                  <button onClick={() => void app.act(slot, { type: "undo" })}>Undo</button>
                </Show>
              </Show>
            </Show>
          </div>
        }</Show>
      </li>}</For>
    </ol>
    <Show when={app.page()?.condensed}><p class="muted">Partial timeline. Narrow the filter or open one day.</p></Show>
  </aside>;
}
