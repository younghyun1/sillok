import { createEffect, createSignal, For, Show } from "solid-js";
import { initial, rate, shift, today, weekday } from "./calendar.ts";
import type { Entry, Ref, Report } from "./model.ts";
import { useWorkspace } from "./workspace.tsx";
import { explain } from "./ui.tsx";
import { labels, MarkIcon } from "./chores.tsx";

export function History(props: { item: Ref }) {
  const app = useWorkspace();
  const [entries, setEntries] = createSignal<[number, Entry][]>([]);
  const [before, setBefore] = createSignal<number | null>(null);
  const [visible, setVisible] = createSignal(false);
  const [week, setWeek] = createSignal<Report>();
  const [error, setError] = createSignal("");

  createEffect(() => ({ item: props.item, version: app.refresh() }), ({ item }) => {
    let active = true;
    const query = { ...initial(), only: item, pane: "insights" as const, date: shift(today(), -6), limit: 1 };
    void app.client.request("report", { query, days: 7 }).then(value => { if (active) setWeek(value); })
      .catch(reason => { if (active) setError(explain(reason)); });
    return () => { active = false; };
  });
  createEffect(() => ({ cursor: before(), shown: visible(), key: props.item, version: app.refresh() }), ({ cursor, shown, key }) => {
    if (!shown) return;
    let active = true;
    void app.client.request("history", { key, before: cursor }).then(value => { if (active) setEntries(value); })
      .catch(reason => { if (active) setError(explain(reason)); });
    return () => { active = false; };
  });

  return <section class="stack audit">
    <Show when={week()?.days.some(({ counts: c }) => c.done + c.missed + c.paused + c.skipped + c.upcoming > 0)}>
      <h3>Last seven days</h3>
      <div class="mini-days">
        <For each={week()?.days}>{(day, index) => {
          const mark = () => week()?.chores.rows[0]?.marks[index()];
          const label = () => {
            const value = mark();
            return day.date + " · " + (value ? labels[value] : rate(day.counts));
          };
          return <div title={label()} role="img" aria-label={label()}>
            <small>{weekday(day.date)}</small>
            <Show when={mark()} keyed fallback={<strong>{rate(day.counts)}</strong>}>
              {value => <MarkIcon mark={value} />}
            </Show>
          </div>;
        }}</For>
      </div>
    </Show>
    <details onToggle={event => setVisible(event.currentTarget.open)}>
      <summary>History</summary>
      <ol>
        <For each={entries()}>{([, entry]) => <li>
          <strong>{entry.label}</strong> {entry.conflict && " · Conflicting edit"}
          <small>{new Date(entry.at).toLocaleString()} · {entry.author === app.state().account ? "You" : entry.author}</small>
        </li>}</For>
      </ol>
      <Show when={entries().length === 128}><button type="button" onClick={() => setBefore(entries().at(-1)?.[0] ?? null)}>Older</button></Show>
      <Show when={before()}><button type="button" onClick={() => setBefore(null)}>Most recent</button></Show>
    </details>
    <Show when={error()}><p role="alert">{error()}</p></Show>
  </section>;
}
