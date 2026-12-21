import { createEffect, createSignal, For, Show } from "solid-js";
import { initial, rate, shift, today, weekday } from "./calendar.ts";
import type { Entry, Pagination, Ref, Report } from "./model.ts";
import { useWorkspace } from "./workspace.tsx";
import { explain } from "./ui.tsx";
import { Pager } from "./pager.tsx";
import { labels, MarkIcon } from "./chores.tsx";

export function History(props: { item: Ref }) {
  const app = useWorkspace();
  const [entries, setEntries] = createSignal<[number, Entry][]>([]);
  const [number, setNumber] = createSignal(1);
  const [position, setPosition] = createSignal<Pagination>({ number: 1, pages: 1, total: 0 });
  const [size, setSize] = createSignal(16);
  const [busy, setBusy] = createSignal(false);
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
  createEffect(() => ({ number: number(), limit: size(), shown: visible(), key: props.item, version: app.refresh() }), ({ number, limit, shown, key }) => {
    if (!shown) return;
    let active = true;
    setBusy(true);
    void app.client.request("history_page", { key, number, limit }).then(value => {
      if (active) {
        setEntries(value.rows);
        setPosition(value.pagination);
        setNumber(value.pagination.number);
        setError("");
      }
    }).catch(reason => { if (active) { setEntries([]); setError(explain(reason)); } })
      .finally(() => { if (active) setBusy(false); });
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
      <Show when={position().total >= 16}>
        <Pager name="Item activity pages" size={size()} number={position().number} pages={position().pages}
          resize={limit => { setSize(limit); setNumber(1); }} jump={setNumber} busy={busy()} />
      </Show>
      <ol aria-busy={busy() ? "true" : "false"}>
        <For each={entries()}>{([, entry]) => <li>
          <strong>{entry.label}</strong> {entry.conflict && " · Conflicting edit"}
          <small>{new Date(entry.at).toLocaleString()} · {entry.author === app.state().account ? "You" : entry.author}</small>
        </li>}</For>
      </ol>
    </details>
    <Show when={error()}><p role="alert">{error()}</p></Show>
  </section>;
}
