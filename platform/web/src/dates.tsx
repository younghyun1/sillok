import { createMemo, createSignal, For, onSettled, Show } from "solid-js";
import { CalendarDays, ChevronLeft, ChevronRight } from "lucide";
import { dateOf, monthDays, monthTitle, moveMonth, offset, shift, startDay, today, week, weekdays } from "./calendar.ts";
import { Icon } from "./ui.tsx";
import { useWorkspace } from "./workspace.tsx";

type Props = { label: string; value: string; change: (value: string) => void; required?: boolean };

function Month(props: Props & { close: () => void }) {
  const [cursor, setCursor] = createSignal(props.value || today());
  const first = () => cursor().slice(0, 7) + "-01";
  const days = createMemo(() => monthDays(first()));
  const blanks = createMemo(() => Array.from({ length: offset(first()) }, (_, i) => i));
  let grid: HTMLDivElement | undefined;
  function focus(): void { grid?.querySelector<HTMLButtonElement>('button[tabindex="0"]')?.focus(); }
  onSettled(focus);
  function choose(day: string): void { props.change(day); props.close(); }
  function move(event: KeyboardEvent): void {
    if (event.isComposing || event.altKey || event.ctrlKey || event.metaKey) return;
    const date = cursor();
    let next: string;
    switch (event.key) {
      case "ArrowLeft": next = shift(date, -1); break;
      case "ArrowRight": next = shift(date, 1); break;
      case "ArrowUp": next = shift(date, -7); break;
      case "ArrowDown": next = shift(date, 7); break;
      case "Home": next = shift(date, -offset(date)); break;
      case "End": next = shift(date, 6 - offset(date)); break;
      case "PageUp": next = moveMonth(date, event.shiftKey ? -12 : -1); break;
      case "PageDown": next = moveMonth(date, event.shiftKey ? 12 : 1); break;
      default: return;
    }
    event.preventDefault();
    event.stopPropagation();
    if (next.length !== 10 || next.startsWith("0000")) return;
    setCursor(next);
    onSettled(focus);
  }

  return <div class="month-picker" role="group" aria-label={props.label + " calendar"} onKeyDown={event => {
    if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); props.close(); }
  }}>
    <div class="month-heading">
      <button class="square" type="button" aria-label="Previous month" onClick={() => setCursor(moveMonth(cursor(), -1))}><Icon name={ChevronLeft}/></button>
      <strong aria-live="polite">{monthTitle(first())}</strong>
      <button class="square" type="button" aria-label="Next month" onClick={() => setCursor(moveMonth(cursor(), 1))}><Icon name={ChevronRight}/></button>
    </div>
    <div class="date-grid" ref={el => { grid = el; }} onKeyDown={move}>
      <For each={weekdays}>{name => <span>{name}</span>}</For>
      <For each={blanks()}>{() => <span aria-hidden="true"/>}</For>
      <For each={days()}>{date => <button type="button" tabindex={date === cursor() ? 0 : -1}
        aria-current={date === today() ? "date" : undefined} aria-pressed={date === props.value ? "true" : "false"}
        aria-label={date} onFocus={() => setCursor(date)} onClick={() => choose(date)}>{dateOf(date).getDate()}</button>}</For>
    </div>
    <div class="month-heading">
      <button type="button" class="quiet" onClick={() => choose(today())}>Today</button>
      <Show when={!props.required && props.value}><button type="button" class="quiet" onClick={() => choose("")}>Clear</button></Show>
      <button type="button" class="quiet" onClick={props.close}>Cancel</button>
    </div>
  </div>;
}

/** Keep direct keyboard entry and the platform date control alongside a consistent Monday-first picker. */
export function DateField(props: Props) {
  const [open, setOpen] = createSignal(false);
  let trigger: HTMLButtonElement | undefined;
  function close(): void { setOpen(false); onSettled(() => trigger?.focus()); }
  return <div class={["date-field", { "date-open": open() }]}>
    <div class="date-input">
      <label>{props.label}<input type="date" value={props.value} min="0001-01-01" max="9999-12-31"
        onInput={e => { const value = e.currentTarget.value; if (value || !props.required) props.change(value); }} /></label>
      <button type="button" class="outline" aria-label={"Choose " + props.label.toLowerCase()} ref={el => { trigger = el; }}
        aria-expanded={open() ? "true" : "false"} onClick={() => setOpen(!open())}><Icon name={CalendarDays} /></button>
    </div>
    <Show when={open()}><Month {...props} close={close} /></Show>
  </div>;
}

/** One week in seven fixed columns, with both month names at a boundary. */
export function WeekStrip() {
  const app = useWorkspace();
  const [open, setOpen] = createSignal(false);
  const selected = () => app.query().date;
  const dates = createMemo(() => week(selected(), startDay()));
  const heading = createMemo(() => {
    const first = dates()[0] ?? selected();
    const last = dates()[6] ?? selected();
    if (first.slice(0, 7) === last.slice(0, 7)) return monthTitle(first);
    const start = dateOf(first).toLocaleDateString(undefined, { month: "short", year: first.slice(0, 4) === last.slice(0, 4) ? undefined : "numeric" });
    return start + " – " + dateOf(last).toLocaleDateString(undefined, { month: "short", year: "numeric" });
  });
  let trigger: HTMLButtonElement | undefined;
  function close(): void { setOpen(false); onSettled(() => trigger?.focus()); }
  function select(date: string): void { if (date !== selected()) app.filter({ date }); }
  return <div class="week-strip">
    <div class="week-head">
      <button type="button" aria-label="Go to date" aria-expanded={open() ? "true" : "false"}
        ref={el => { trigger = el; }} onClick={() => setOpen(!open())}>
        <Icon name={CalendarDays} size={16}/><strong>{heading()}</strong>
      </button>
      <div>
        <button class="square" aria-label="Previous week" onClick={() => select(shift(selected(), -7))}><Icon name={ChevronLeft}/></button>
        <button class="quiet" aria-label="Jump to today" onClick={() => select(today())}>Today</button>
        <button class="square" aria-label="Next week" onClick={() => select(shift(selected(), 7))}><Icon name={ChevronRight}/></button>
      </div>
    </div>
    <Show when={open()} fallback={
      <div class="week" role="group" aria-label="Choose day">
        <For each={dates()}>{(date, i) => <button aria-pressed={date === selected() ? "true" : "false"} aria-label={date}
          class={{ current: date === today() }} onClick={() => select(date)}>
          <span>{weekdays[i()]}</span><strong>{dateOf(date).getDate()}</strong>
        </button>}</For>
      </div>
    }>
      <Month label="Go to date" value={selected()} change={select} required close={close} />
    </Show>
  </div>;
}
