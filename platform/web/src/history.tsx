import { createEffect, createSignal, For, Show } from "solid-js";
import { initial, rate, shift, today, weekday } from "./calendar.ts";
import type { Entry, Ref, Report } from "./model.ts";
import { useWorkspace } from "./workspace.tsx";
import { explain } from "./ui.tsx";
import { Pager } from "./pager.tsx";
import { advance, back, firstPage, type Turn } from "./paging.ts";
import { labels, MarkIcon } from "./chores.tsx";

export function History(props: { item: Ref }) {
  const app = useWorkspace();
  const [entries, setEntries] = createSignal<[number, Entry][]>([]);
  const [before, setBefore] = createSignal<number | null>(null);
  const [trail, setTrail] = createSignal(firstPage<number>());
  const [size, setSize] = createSignal(16);
  const [busy, setBusy] = createSignal(false);
  const [visible, setVisible] = createSignal(false);
  const [week, setWeek] = createSignal<Report>();
  const [error, setError] = createSignal("");

  function turn(action: Turn): void {
    if (busy()) return;
    const current = trail();
    if (action === "next" && entries().length > size()) {
      setTrail(advance(current, before()));
      setBefore(entries()[size() - 1]?.[0] ?? null);
    } else if (action === "previous") {
      setTrail(back(current));
      setBefore(current.previous.at(-1) ?? null);
    } else {
      if (typeof action === "number") setSize(action);
      setTrail(firstPage<number>());
      setBefore(null);
    }
  }
  createEffect(() => ({ item: props.item, version: app.refresh() }), ({ item }) => {
    let active = true;
    const query = { ...initial(), only: item, pane: "insights" as const, date: shift(today(), -6), limit: 1 };
    void app.client.request("report", { query, days: 7 }).then(value => { if (active) setWeek(value); })
      .catch(reason => { if (active) setError(explain(reason)); });
    return () => { active = false; };
  });
  createEffect(() => ({ cursor: before(), limit: size() + 1, shown: visible(), key: props.item, version: app.refresh() }), ({ cursor, limit, shown, key }) => {
    if (!shown) return;
    let active = true;
    setBusy(true);
    void app.client.request("history", { key, before: cursor, limit }).then(value => {
      if (active) { setEntries(value); setError(""); }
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
      <Show when={trail().number > 1 || entries().length >= 16}>
        <Pager name="Item activity pages" size={size()} number={trail().number} previous={trail().previous.length > 0}
          next={entries().length > size()} turn={turn} busy={busy()} />
      </Show>
      <ol aria-busy={busy() ? "true" : "false"}>
        <For each={entries().slice(0, size())}>{([, entry]) => <li>
          <strong>{entry.label}</strong> {entry.conflict && " · Conflicting edit"}
          <small>{new Date(entry.at).toLocaleString()} · {entry.author === app.state().account ? "You" : entry.author}</small>
        </li>}</For>
      </ol>
    </details>
    <Show when={error()}><p role="alert">{error()}</p></Show>
  </section>;
}
