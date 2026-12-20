import { createEffect, createMemo, For, Show } from "solid-js";
import { ChevronLeft, ChevronRight, History } from "lucide";
import { displayClock } from "./calendar.ts";
import { Icon } from "./ui.tsx";
import { useWorkspace } from "./workspace.tsx";

export function HistoryMode() {
  const app = useWorkspace();
  const daily = () => app.query().pane === "journal";
  return <div class="history-mode">
    <div class="segments" role="group" aria-label="History mode">
      <button aria-pressed={daily() ? "true" : "false"} onClick={() => app.filter({ pane: "journal" })}>By day</button>
      <button aria-pressed={!daily() ? "true" : "false"} onClick={() => app.filter({ pane: "history" })}>All items</button>
    </div>
    <Show when={daily()}>
      <input aria-label="Activity date" type="date" value={app.query().date} onChange={e => {
        if (e.currentTarget.value) app.filter({ date: e.currentTarget.value });
      }} />
    </Show>
    <select aria-label="History archive" value={app.query().archive ?? ""} onChange={e =>
      app.filter({ archive: e.currentTarget.value || null, category: null, view: null, parent: null })}>
      <option value="">All archives</option>
      <For each={app.state().archives}>{a => <option value={a.scope.archive}>{a.name}</option>}</For>
    </select>
  </div>;
}

export function DayHistory() {
  const app = useWorkspace();
  const entries = createMemo(() => app.page()?.timeline.filter(tick => tick.activity));
  const names = createMemo(() => new Map(app.state().archives.map(a => [a.scope.archive, a.name])));
  let moved = false;
  let list: HTMLOListElement | undefined;
  function turn(older: boolean): void {
    moved = true;
    if (older || app.trail().length) app.turn(older);
    else app.filter({});
  }
  createEffect(() => app.page(), () => {
    if (!moved) return;
    moved = false;
    if (!document.querySelector("dialog[open]")) list?.querySelector("button")?.focus();
  });
  return <section aria-label="Activity by day" aria-busy={app.busy() ? "true" : "false"}>
    <Show when={app.page()} fallback={<p class="muted">{app.busy() ? "Reading history…" : "Unable to load history."}</p>}>
      <Show when={entries()?.length} fallback={
        <div class="empty"><Icon name={History} size={32} /><h2>No activity on this day</h2>
          <p>Choose another date or switch to All items.</p>
        </div>}>
        <ol class="task-list journal-list" ref={el => { list = el; }}>
          <For each={entries()} keyed={tick => tick.key.archive + "/" + tick.activity?.operation}>{row =>
            <li><button class="tick-item" onClick={() => void app.open(row().key)}>
              <time datetime={row().when}>{displayClock(row().when)}</time>
              <span>{row().label}
                <small>{names().get(row().key.archive)} · {row().activity?.author === app.state().account ? "You" : "Member"}
                  <Show when={row().activity?.conflict}> · Conflicting edit</Show>
                </small>
              </span>
            </button></li>
          }</For>
        </ol>
        <p class="muted">Showing current titles. Open an item to review its changes.</p>
      </Show>
      <div class="pager">
        <Show when={app.query().after}><button disabled={app.busy()} onClick={() => turn(false)}>
          <Icon name={ChevronLeft} />{app.trail().length ? "More recent" : "Most recent"}
        </button></Show>
        <Show when={app.page()?.next}><button disabled={app.busy()} onClick={() => turn(true)}>
          Earlier<Icon name={ChevronRight} />
        </button></Show>
      </div>
    </Show>
  </section>;
}
