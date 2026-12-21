import { useNavigate } from "@solidjs/router";
import { createEffect, createMemo, createSignal, For, Show } from "solid-js";
import { ArrowLeft, Download } from "lucide";
import { rate, shift, today } from "./calendar.ts";
import { ByHour, CheckIns, navigation, tabStop } from "./heatmap.tsx";
import { ChoreList, ChoreDetail, labels } from "./chores.tsx";
import type { Query, Report } from "./model.ts";
import { csv, merge, summary } from "./totals.ts";
import { Dialog, download, explain, Icon } from "./ui.tsx";
import { useWorkspace } from "./workspace.tsx";

export default function Insights() {
  const app = useWorkspace();
  const navigate = useNavigate();
  const { range: length, setRange: setLength, through: end, setThrough: setEnd } = app;
  const [report, setReport] = createSignal<Report>();
  const [error, setError] = createSignal("");
  const [exporting, setExporting] = createSignal(false);
  const start = () => shift(end(), 1 - length());
  const source = () => app.state().archives.find(a => a.scope.archive === app.query().archive)?.name ?? "All archives";
  let previous: Query["only"];
  // Only move focus on transitions between the overview and a chore. Background
  // refreshes must leave keyboard users on their current control.
  createEffect(() => report(), value => {
    if (!value) return;
    const current = app.query().only;
    if (previous?.archive === current?.archive && previous?.item === current?.item) return;
    const target = current ? "chore-title" : "chore-" + previous?.archive + "-" + previous?.item;
    previous = current;
    (document.getElementById(target) ?? document.getElementById("check-ins-heading"))?.focus();
  });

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
    app.filter({ date, pane: "today", only: app.query().only ?? null });
    void navigate("/");
  }
  function amount(n: number, scale: number): string {
    return (n / 10 ** scale).toLocaleString(undefined, { maximumFractionDigits: scale });
  }

  return <section class="page insights">
    <div class="heading">
      <button class="square" aria-label="Back to Today" onClick={() => { app.filter({ pane: "today", date: today() }); void navigate("/"); }}>
        <Icon name={ArrowLeft}/></button>
      <h1 id="check-ins-heading" tabindex="-1">Insights</h1>
      <div class="push" />
      <button class="outline" disabled={!report() || !!report()?.incomplete} onClick={() => setExporting(true)}>
        <Icon name={Download} />CSV
      </button>
    </div>
    <div class="fields filters report-filters">
      <Show when={app.query().only} fallback={
        <label>Archive<select value={app.query().archive ?? ""} onChange={e => app.filter({ archive: e.currentTarget.value || null, category: null, view: null })}>
          <option value="">All archives</option>
          <For each={app.state().archives}>{a => <option value={a.scope.archive}>{a.name}</option>}</For>
        </select></label>
      }>
        <button class="quiet back-check-ins" onClick={() => app.filter({ only: null })}>
          <Icon name={ArrowLeft} size={16} />All check-ins
        </button>
      </Show>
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
      const selected = value.chores.rows.find(row => row.key.archive === app.query().only?.archive &&
        row.key.item === app.query().only?.item);
      return <>
        <Show when={value.incomplete}><p role="alert">Partial results. Choose a shorter range or a single archive.</p></Show>
        <Show when={!app.query().only}><ChoreList report={value} /></Show>
        <Show when={selected} keyed>{row => <ChoreDetail row={row} inspect={inspect} />}</Show>
        <Show when={!selected && app.query().only} keyed>{key => <section class="panel">
          <h2 id="chore-title" tabindex="-1">One task</h2>
          <button class="outline" onClick={() => void app.open(key)}>View details</button>
        </section>}</Show>
        <CheckIns days={value.days} zone={app.query().zone} inspect={inspect} chore={selected} />
        <div>
          <div class="metrics">
            <section><strong>{rate(total())}</strong><span>{count ? total().done + " of " + count + " due check-ins" : "Nothing due yet"}</span></section>
            <section><strong>{total().missed}</strong><span>Unlogged</span></section>
            <section><strong>{total().skipped}</strong><span>Skipped</span></section>
            <section><strong>{total().late}</strong><span>After planned time</span></section>
          </div>
          <Show when={selected}><small>Unlogged counts individual times already due, including today. Gaps count past days without a check-in.</small></Show>
        </div>
        <Show when={value.amounts.length}>
          <section class="panel"><h2>Recorded amounts</h2>
            <For each={value.amounts}>{row => <p>{amount(row.amount, row.scale)} {row.unit}</p>}</For>
          </section>
        </Show>
        <ByHour samples={value.hours} />
        <details class="panel"><summary>Daily totals and work activity</summary>
          <div class="scroll"><table onKeyDown={navigation(1, 1)} onFocusIn={tabStop}>
            <thead><tr><th>Date</th><th>Done</th><th>Unlogged</th><th>Skipped</th><th>Paused</th><th>Upcoming</th><th>Late</th><th>Work events</th></tr></thead>
            <tbody><For each={value.days}>{(day, i) => <tr>
              <th scope="row"><button tabindex={i() === 0 ? 0 : -1} onClick={() => inspect(day.date)}>{day.date}
                <Show when={selected?.marks[i()]} keyed>{mark => " · " + labels[mark]}</Show></button></th>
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
