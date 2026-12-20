import { useNavigate } from "@solidjs/router";
import { createEffect, createMemo, createSignal, For, Show } from "solid-js";
import { ArrowLeft, Download } from "lucide";
import { dateOf, displayDay, rate, shift, today, weekday } from "./calendar.ts";
import type { Query, Report } from "./model.ts";
import { csv, describe, merge, status, summary } from "./totals.ts";
import { Dialog, download, explain, Icon } from "./ui.tsx";
import { useWorkspace } from "./workspace.tsx";

const colors = ["Empty", "Paused", "Upcoming", "Missed", "Partial", "Complete", "Skipped"];
const daysOfWeek = Array.from({ length: 7 }, (_, i) => weekday("2024-01-0" + (i + 1)));
const hours = Array.from({ length: 24 }, (_, n) => n);

export default function Insights() {
  const app = useWorkspace();
  const navigate = useNavigate();
  const [length, setLength] = createSignal(91);
  const [end, setEnd] = createSignal(today());
  const [report, setReport] = createSignal<Report>();
  const [error, setError] = createSignal("");
  const [selection, setSelection] = createSignal("");
  const [exporting, setExporting] = createSignal(false);
  const start = () => shift(end(), 1 - length());
  const source = () => app.state().archives.find(a => a.scope.archive === app.query().archive)?.name ?? "All archives";
  const first = () => (dateOf(start()).getDay() + 6) % 7;

  async function collect(input: Query, days: number, date: string, valid: () => boolean): Promise<void> {
    const query: Query = { ...input, after: null, pane: "insights", date, limit: 128 };
    const result = await app.client.request("report", { query, days });
    // One worker turn per page keeps the editor available during a large report.
    for (let page = 1; page < 1024 && valid() && result.next; ++page) {
      query.after = result.next;
      merge(result, await app.client.request("report", { query, days }));
    }
    if (valid()) {
      result.incomplete ||= !!result.next;
      setReport(result);
    }
  }

  createEffect(() => ({ input: app.query(), days: length(), date: start(), version: app.refresh() }),
    ({ input, days, date }) => {
      let valid = true;
      setError("");
      setSelection("");
      setReport(undefined);
      void collect(input, days, date, () => valid).catch(error => { if (valid) setError(explain(error)); });
      return () => { valid = false; };
    });

  createEffect(() => [app.foreground(), report()?.refresh_ms] as const, ([visible, deadline]) => {
    if (!visible || deadline == null || deadline - Date.now() > 86_400_000) return;
    const timer = setTimeout(app.reload, Math.max(5, deadline - Date.now()));
    return () => clearTimeout(timer);
  });

  function inspect(date: string): void {
    app.filter({ date, pane: "history" });
    void navigate("/");
  }
  function amount(n: number, scale: number): string {
    return (n / 10 ** scale).toLocaleString(undefined, { maximumFractionDigits: scale });
  }

  return <section class="page insights">
    <div class="heading">
      <button class="square" aria-label="Back to Today" onClick={() => { app.filter({ pane: "today" }); void navigate("/"); }}>
        <Icon name={ArrowLeft}/></button>
      <h1>Insights</h1>
      <div class="push" />
      <button class="outline" disabled={!report() || !!report()?.incomplete} onClick={() => setExporting(true)}>
        <Icon name={Download} />CSV
      </button>
    </div>
    <Show when={app.query().only} keyed>{key =>
      <div class="notice"><span>{app.page()?.items.find(row => row.key.archive === key.archive &&
        row.key.item === key.item)?.title ?? "One task"}</span>
        <button onClick={() => app.filter({ only: null })}>Entire archive</button>
      </div>
    }</Show>
    <div class="fields filters">
      <label>Archive<select value={app.query().archive ?? ""} onChange={e => app.filter({ archive: e.currentTarget.value || null, category: null, view: null })}>
        <option value="">All archives</option>
        <For each={app.state().archives}>{a => <option value={a.scope.archive}>{a.name}</option>}</For>
      </select></label>
      <label>Range<select value={length()} onChange={e => setLength(Number(e.currentTarget.value))}>
        <option value="7">7 days</option><option value="28">4 weeks</option>
        <option value="91">13 weeks</option><option value="365">365 days</option>
      </select></label>
      <label>Through<input type="date" value={end()} onChange={e => { if (e.currentTarget.value) setEnd(e.currentTarget.value); }} /></label>
    </div>
    <Show when={error()}><p role="alert">{error()}</p></Show>
    <Show when={report()} keyed fallback={<Show when={!error()}><p role="status">Counting local records…</p></Show>}>{value => {
      const total = createMemo(() => summary(value));
      const count = total().done + total().missed;
      return <>
        <Show when={value.incomplete}><p role="alert">Partial results. Choose a shorter range or a single archive.</p></Show>
        <div class="metrics">
          <section><strong>{rate(total())}</strong><span>{total().done} of {count} elapsed opportunities</span></section>
          <section><strong>{total().missed}</strong><span>Missed</span></section>
          <section><strong>{total().skipped}</strong><span>Skipped</span></section>
          <section><strong>{total().late}</strong><span>Late</span></section>
        </div>
        <section class="panel stack">
          <div class="section-head"><h2>Daily check-ins</h2><span>{displayDay(start())} to {displayDay(end())} · {app.query().zone}</span></div>
          <div class="scroll">
            <div class="calendar-heatmap">
              <For each={daysOfWeek}>{day => <span>{day}</span>}</For>
              <For each={Array.from({ length: first() }, (_, i) => i)}>{() => <span />}</For>
              <For each={value.days}>{day => {
                const label = day.date + " · " + describe(day.counts) + ", " + day.work + " work events";
                return <button class="cell" data-state={status(day.counts)} aria-label={label} title={label}
                  onMouseEnter={() => setSelection(label)} onFocus={() => setSelection(label)}
                  onClick={() => inspect(day.date)} />;
              }}</For>
            </div>
          </div>
          <div class="legend"><For each={colors}>{color => <span><i class="cell" data-state={color} />{color}</span>}</For></div>
          <small aria-live="polite">{selection() || "Select a day to review its planned and actual times."}</small>
        </section>
        <Show when={value.amounts.length}>
          <section class="panel"><h2>Recorded amounts</h2>
            <For each={value.amounts}>{row => <p>{amount(row.amount, row.scale)} {row.unit}</p>}</For>
          </section>
        </Show>
        <details class="panel"><summary>Day of week and hour</summary>
          <div class="scroll"><table class="hours">
            <thead><tr><th scope="col">Day</th><For each={hours}>{hour => <th scope="col">{hour}</th>}</For></tr></thead>
            <tbody><For each={daysOfWeek}>{(day, i) => <tr><th scope="row">{day}</th>
              <For each={hours}>{hour => <td><Show when={value.hours[i() * 24 + hour]} keyed>{sample =>
                <button class="cell" data-state={status(sample)} aria-label={describe(sample)} title={describe(sample)}
                  onClick={() => setSelection(day + " " + hour + "h · " + describe(sample))} />
              }</Show></td>}</For>
            </tr>}</For></tbody>
          </table></div>
        </details>
        <details class="panel"><summary>Daily totals and work activity</summary>
          <div class="scroll"><table>
            <thead><tr><th>Date</th><th>Done</th><th>Missed</th><th>Skipped</th><th>Paused</th><th>Upcoming</th><th>Late</th><th>Work events</th></tr></thead>
            <tbody><For each={value.days}>{day => <tr>
              <th scope="row"><button onClick={() => inspect(day.date)}>{day.date}</button></th>
              <td>{day.counts.done}</td><td>{day.counts.missed}</td><td>{day.counts.skipped}</td><td>{day.counts.paused}</td>
              <td>{day.counts.upcoming}</td><td>{day.counts.late}</td><td>{day.work}</td>
            </tr>}</For></tbody>
          </table></div>
        </details>
        <Show when={exporting()}><Dialog title="Export plaintext CSV?" narrow close={() => setExporting(false)}>
          <div class="stack"><p>{source()} · {start()} to {end()} · {app.query().zone}</p>
            <p>This file includes daily counts and work activity. Anyone with the file can read them.</p>
            <button class="primary" onClick={() => {
              download(new Blob([csv(value)], { type: "text/csv" }), "sillok-" + end() + ".csv");
              setExporting(false);
            }}>Export plaintext</button>
          </div>
        </Dialog></Show>
      </>;
    }}</Show>
  </section>;
}
