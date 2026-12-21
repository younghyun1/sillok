import { Pager } from "./pager.tsx";
import { createMemo, For, Show } from "solid-js";
import { ChevronRight, Plus } from "lucide";
import { dateOf, displayDay, today, weekday } from "./calendar.ts";
import type { Chore, Mark, Report } from "./model.ts";
import { Icon } from "./ui.tsx";
import { useWorkspace } from "./workspace.tsx";
import "./styles/chores.css";

export const labels: Record<Mark, string> = {
  done: "Done", partial: "Partial", gap: "Gap", open: "Still open",
  planned: "Upcoming", skipped: "Skipped", paused: "Paused", rest: "Not scheduled",
};

const symbols: Record<Mark, string> = {
  done: "✓", partial: "◐", gap: "×", open: "○", planned: "•", skipped: "/", paused: "Ⅱ", rest: "",
};

export function MarkIcon(props: { mark: Mark; date?: string | undefined }) {
  return <span class="chore-mark" data-mark={props.mark} aria-hidden="true">
    <Show when={props.date} keyed>{date => <span class="mark-date">{dateOf(date).getDate()}</span>}</Show>
    {symbols[props.mark]}
  </span>;
}

export function Legend() {
  return <div class="legend chore-legend">
    <For each={Object.entries(labels)}>{([mark, name]) =>
      <span><MarkIcon mark={mark as Mark} /> {name}</span>}</For>
  </div>;
}

const totals = (row: Chore) => row.checked + (row.checked === 1 ? " day" : " days") +
  " checked in · " + row.gaps + (row.gaps === 1 ? " gap" : " gaps");

/** The strip and its title are one button. Exact dates and counts are in the full calendar. */
export function ChoreList(props: { report: Report }) {
  const app = useWorkspace();
  const size = 6;
  const rows = () => props.report.chores.rows;
  const pages = () => Math.ceil(rows().length / size);
  const current = () => Math.min(app.chorePage(), Math.max(pages(), 1));
  const visible = () => rows().slice((current() - 1) * size, current() * size);
  const recent = createMemo(() => props.report.days.slice(-14));
  const range = createMemo(() => recent().map(d => displayDay(d.date)));
  return <section class="panel stack chores">
    <div class="section-head">
      <h2>Chore check-ins</h2>
      <Show when={!app.readonly}>
        <button class="quiet" onClick={() => void app.open(undefined, "Chore")}><Icon name={Plus} size={16} />Add chore</button>
      </Show>
    </div>
    <Show when={rows().length} fallback={<Show when={!props.report.chores.more}>
      <p>No chores in this range. Try one small action after something you already do, like stretching after breakfast.</p>
    </Show>}>
      <div class="chore-list">
        <div class="chore-head">
          <p>{range()[0]} to {range().at(-1)} · Totals for {props.report.days.length} days</p>
          <div class="chore-strip" aria-hidden="true">
            <For each={recent()}>{day => <span class="strip-day" data-today={day.date === today() ? "true" : undefined}>
              <span>{weekday(day.date).slice(0, 2)}</span>
              <span>{dateOf(day.date).getDate()}</span>
            </span>}</For>
          </div>
        </div>
        <For each={visible()}>{row => <button class="chore-row" id={"chore-" + row.key.archive + "-" + row.key.item}
          onClick={() => app.filter({ only: row.key })}>
          <span class="chore-id">
            <strong>{row.title}</strong>
            <small>{app.state().archives.find(a => a.scope.archive === row.key.archive)?.name} · {totals(row)}</small>
          </span>
          <span class="chore-strip" aria-hidden="true">
            <For each={row.marks.slice(-14)}>{(mark, i) =>
              <span title={range()[i()] + " · " + labels[mark]}><MarkIcon mark={mark} /></span>}</For>
          </span>
          <Icon name={ChevronRight} size={16} />
        </button>}</For>
      </div>
      <Show when={pages() > 1}>
        <Pager name="Chore pages" number={current()} pages={pages()} previous={current() > 1} next={current() < pages()}
          turn={action => app.setChorePage(action === "first" ? 1 : current() + (action === "next" ? 1 : -1))} />
      </Show>
      <Legend />
      <p>A gap is a past scheduled day with no check-in. Partial days count as checked in.</p>
    </Show>
    <Show when={props.report.chores.more}><p role="status">Some chores are hidden. Filter by archive or shorten the range.</p></Show>
  </section>;
}

export function ChoreDetail(props: { row: Chore; inspect: (day: string) => void }) {
  const app = useWorkspace();
  return <section class="panel stack">
    <div class="section-head">
      <h2 class="chore-name" id="chore-title" tabindex="-1">{props.row.title}</h2>
      <span>{app.state().archives.find(a => a.scope.archive === props.row.key.archive)?.name}</span>
    </div>
    <p>{totals(props.row)}</p>
    <div class="actions">
      <button class="primary" onClick={() => props.inspect(today())}>Open today</button>
      <button class="outline" onClick={() => void app.open(props.row.key)}>Details</button>
      <Show when={props.row.last_gap} keyed>{date =>
        <button class="quiet" onClick={() => props.inspect(date)}>Last gap · {displayDay(date)}</button>
      }</Show>
    </div>
    <Show when={props.row.gaps > 0}><p>{props.row.returns
      ? "You picked this up again " + (props.row.returns === 1 ? "once" : props.row.returns + " times") + " after a break."
      : "Your next check-in counts. Past gaps can stay as they are."}</p></Show>
  </section>;
}
