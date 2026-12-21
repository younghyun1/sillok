import { createEffect, createSignal, For, Show } from "solid-js";
import { ArrowRight } from "lucide";
import { dateOf, displayDay, monthTitle, offset, splitMonths, today, weekday, weekdays } from "./calendar.ts";
import type { Chore, Report } from "./model.ts";
import { labels, Legend, MarkIcon } from "./chores.tsx";
import { describe, status } from "./totals.ts";
import { Icon } from "./ui.tsx";

type Day = Report["days"][number];
const colors = ["Empty", "Paused", "Upcoming", "Missed", "Partial", "Complete", "Skipped"];
const hours = Array.from({ length: 24 }, (_, n) => n);
const month = new Intl.DateTimeFormat(undefined, { month: "short" });
const columns = weekdays.map((label, monday) => ({ label, monday }));

/** A single Tab stop per grid. Include leading blank cells when guarding row ends. */
export function navigation(down: number, across: number, leading = 0, wrap = false) {
  return (event: KeyboardEvent & { currentTarget: HTMLElement }) => {
    if (event.altKey || event.ctrlKey || event.metaKey || event.isComposing) return;
    if (!(event.target instanceof HTMLButtonElement)) return;
    const right = document.documentElement.dir === "rtl" ? -across : across;
    const moves: Record<string, number> = {
      ArrowRight: right, ArrowLeft: -right, ArrowUp: -down, ArrowDown: down,
      Home: -Infinity, End: Infinity,
    };
    const step = moves[event.key];
    if (step === undefined || !Object.hasOwn(moves, event.key)) return;
    event.preventDefault();
    const items = Array.from(event.currentTarget.querySelectorAll("button"));
    const index = items.indexOf(event.target);
    const offset = index + leading;
    if (!wrap && down > 1 && Math.abs(step) === 1 && Math.floor(offset / down) !== Math.floor((offset + step) / down)) return;
    const next = Math.min(items.length - 1, Math.max(0, index + step));
    items[next]?.focus();
  };
}

export function tabStop(event: FocusEvent & { currentTarget: HTMLElement }) {
  if (!(event.target instanceof HTMLButtonElement)) return;
  const previous = event.currentTarget.querySelector<HTMLButtonElement>('button[tabindex="0"]');
  if (previous) previous.tabIndex = -1;
  event.target.tabIndex = 0;
}

/** Calendar days are row-major and share one Tab stop across all their month boundaries. */
export function CheckIns(props: { days: Day[]; zone: string; inspect: (date: string) => void; chore: Chore | undefined }) {
  const begin = props.days[0];
  const end = props.days.at(-1);
  if (!begin || !end) return <p>No days in this range.</p>;
  const [selection, setSelection] = createSignal(end);
  const [heatmap, setHeatmap] = createSignal(false);
  const months = splitMonths(props.days);
  const selected = () => props.chore?.marks[props.days.indexOf(selection())];
  const padding = offset(begin.date);
  const slots = [...Array<undefined>(padding).fill(undefined), ...props.days];
  const headers: string[] = [];
  let previous: number | undefined;
  for (let n = 0; n < slots.length; n += 7) {
    const day = slots[n] ?? begin;
    const date = dateOf(day.date);
    headers.push(previous === date.getMonth() ? String(date.getDate()) : month.format(date));
    previous = date.getMonth();
  }
  let viewport: HTMLDivElement | undefined;
  createEffect(heatmap, horizontal => {
    if (!viewport || !horizontal) return;
    const region = viewport;
    // Keep selected dates in view on rotation without scrolling the document or moving focus.
    const resize = new ResizeObserver(() => {
      const selected = region.querySelector('button:focus') ?? region.querySelector('button[data-current="true"]');
      const days = region.querySelector(".weekday");
      if (!selected || !days) return;
      const frame = region.getBoundingClientRect();
      const labels = days.getBoundingClientRect();
      const target = selected.getBoundingClientRect();
      const rtl = document.documentElement.dir === "rtl";
      const left = (rtl ? frame.left : labels.right) + 5;
      const right = (rtl ? labels.left : frame.right) - 5;
      if (target.left < left) region.scrollLeft += target.left - left;
      else if (target.right > right) region.scrollLeft += target.right - right;
    });
    resize.observe(region);
    return () => resize.disconnect();
  });

  const cell = (row: Day, index: number, numbered: boolean) => {
    const mark = props.chore?.marks[index];
    const label = row.date + " · " + (mark ? labels[mark] + ", " + row.counts.done + " due check-ins completed" :
      describe(row.counts) + ", " + row.work + " work events");
    return <button type="button" class="cell" data-state={mark ? undefined : status(row.counts)} aria-label={label}
      aria-current={row.date === today() ? "date" : undefined} data-current={selection() === row ? "true" : undefined}
      tabindex={row === selection() ? 0 : -1} onMouseEnter={() => setSelection(row)} onFocus={() => setSelection(row)}
      onClick={() => props.inspect(row.date)}>
      <Show when={mark} keyed fallback={numbered ? <span class="mark-date">{dateOf(row.date).getDate()}</span> : null}>
        {value => <MarkIcon mark={value} date={numbered ? row.date : undefined} />}
      </Show>
    </button>;
  };

  return <section class="panel stack">
    <div class="section-head">
      <h2>{props.chore ? "Chore calendar" : "Daily check-ins"}</h2>
      <span>{displayDay(begin.date)} to {displayDay(end.date)} · {props.zone}</span>
      <Show when={props.days.length > 31}>
        <div class="segments" role="group" aria-label="Calendar layout">
          <button aria-pressed={!heatmap() ? "true" : "false"} onClick={() => setHeatmap(false)}>Months</button>
          <button aria-pressed={heatmap() ? "true" : "false"} onClick={() => setHeatmap(true)}>Heatmap</button>
        </div>
      </Show>
    </div>
    <div class={["check-ins", { annual: heatmap() ? props.days.length > 91 : months.length > 1 }]}>
      <Show when={heatmap()} fallback={
        <div class="months" role="group" aria-label="Check-ins by month" onKeyDown={navigation(7, 1, 0, true)}>
          <For each={months}>{group =>
            <section class="report-month">
              <h3>{monthTitle(group.first)}</h3>
              <div class="calendar-heatmap compact">
                <For each={columns}>{column => <span class="weekday">{column.label}</span>}</For>
                <For each={Array.from({ length: group.offset }, (_, i) => i)}>{() => <span aria-hidden="true" />}</For>
                <For each={group.slots}>{index => <Show when={props.days[index]} keyed>{row => cell(row, index, true)}</Show>}</For>
              </div>
            </section>
          }</For>
        </div>
      }>
        <div class="scroll calendar-scroll" ref={el => { viewport = el; }}>
          <div class="calendar-heatmap" role="group" aria-label="Daily heatmap" onKeyDown={navigation(1, 7)}>
            <span class="weekday" />
            <For each={columns}>{column => <span class="weekday">{column.label}</span>}</For>
            <For each={slots}>{(day, index) => <>
              <Show when={index() % 7 === 0}><span class="week-label">{headers[index() / 7]}</span></Show>
              <Show when={day} keyed fallback={<span />}>{row => cell(row, index() - padding, false)}</Show>
            </>}</For>
          </div>
        </div>
      </Show>
      <div class="day-detail">
        <div>
          <h3>{weekday(selection().date, "long")} · {displayDay(selection().date)}</h3>
          <Show when={selected()} keyed>{mark => <p><strong>{labels[mark]}</strong></p>}</Show>
          <p>{selection().counts.done} done · {selection().counts.missed} unlogged</p>
          <p>{selection().counts.skipped} skipped · {selection().counts.paused} paused</p>
          <p>{selection().counts.upcoming} upcoming<Show when={!props.chore}> · {selection().work} work events</Show></p>
        </div>
        <button class="outline" onClick={() => props.inspect(selection().date)}>Open day <Icon name={ArrowRight} size={16} /></button>
      </div>
    </div>
    <Show when={props.chore} fallback={<div class="legend"><For each={colors}>{color =>
      <span><i class="cell" data-state={color} />{color}</span>}</For></div>}><Legend /></Show>
  </section>;
}

export function ByHour(props: { samples: Report["hours"] }) {
  const [selection, setSelection] = createSignal("");
  return <details class="panel"><summary>Day of week and hour</summary>
    <div class="scroll"><table class="hours" onKeyDown={navigation(24, 1)} onFocusIn={tabStop}>
      <thead><tr><th scope="col">Day</th><For each={hours}>{hour => <th scope="col">{hour}</th>}</For></tr></thead>
      <tbody><For each={columns}>{(column, index) => <tr><th scope="row">{column.label}</th>
        <For each={hours}>{hour => <td><Show when={props.samples[column.monday * 24 + hour]} keyed>{sample => {
          const label = column.label + " " + String(hour).padStart(2, "0") + ":00 · " + describe(sample);
          const select = () => setSelection(label);
          return <button class="cell" data-state={status(sample)} tabindex={index() === 0 && !hour ? 0 : -1}
            aria-label={label} onClick={select} onFocus={select} onMouseEnter={select} />;
        }}</Show></td>}</For>
      </tr>}</For></tbody>
    </table></div>
    <p>{selection() || "Choose an hour to review its totals."}</p>
  </details>;
}
