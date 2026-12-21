import { createEffect, createMemo, createSignal, For, Show } from "solid-js";
import { useNavigate } from "@solidjs/router";
import { CalendarClock, Check, ChevronLeft, ChevronRight, CircleCheckBig, Clock3, ListChecks, Plus, Repeat2 } from "lucide";
import { dateOf, displayClock, displayDay, shift, startDay, today, week, weekday } from "./calendar.ts";
import type { Card, Pane } from "./model.ts";
import { useWorkspace } from "./workspace.tsx";
import { Icon } from "./ui.tsx";
import { Timeline } from "./timeline.tsx";
import { Snooze } from "./snooze.tsx";
import { DayHistory, HistoryMode } from "./journal.tsx";
import { Bulk } from "./bulk.tsx";

const titles: Record<Pane, string> = {
  today: "Today", inbox: "Inbox", upcoming: "Upcoming", all: "All tasks", history: "History", journal: "History",
  trash: "Trash", insights: "Insights", search: "Search",
};
type Section = { title: string; items: Card[]; create?: "Task" | "Chore" };
const identity = (item: Card) => item.key.archive + "/" + item.key.item;

export function Agenda() {
  const app = useWorkspace();
  const navigate = useNavigate();
  const [timeline, setTimeline] = createSignal(!!app.query().only);
  const day = () => app.query().date;
  const journal = () => app.query().pane === "journal";
  const dayView = () => app.query().pane === "today" || journal();
  const archiveName = (id: string) => app.state().archives.find(a => a.scope.archive === id)?.name;
  const groups = createMemo<Section[]>(() => {
    const cards = app.page()?.items ?? [];
    if (cards[0]?.section) {
      const sections: Section[] = [];
      let section: Section | undefined;
      for (const card of cards) {
        if (card.section || !section) {
          section = { title: card.section ?? "Items", items: [] };
          sections.push(section);
        }
        section.items.push(card);
      }
      return sections;
    }
    if (dayView()) return [
      { title: "Chores", create: "Chore" as const, items: cards.filter(item => item.scheduled) },
      { title: "Tasks", create: "Task" as const, items: cards.filter(item => !item.scheduled) },
    ].filter(group => group.items.length > 0);
    return cards.length ? [{ title: app.query().pane === "trash" ? "Retracted items" : "Items", items: cards }] : [];
  });
  const finished = createMemo(() =>
    (app.page()?.timeline ?? []).filter(tick => tick.finished).reverse());
  const heading = createMemo(() => {
    const query = app.query();
    if (query.view) return app.state().catalog.views.find(([id, , v]) =>
      id === query.view?.archive && v.id === query.view.item)?.[2].name ?? "Saved view";
    if (query.category) return app.state().catalog.groups.find(([id, , g]) =>
      id === query.archive && g.id === query.category)?.[2].name ?? "Category";
    if (query.parent) return "Subtasks";
    if (query.archive) return archiveName(query.archive) ?? "Archive";
    return query.pane === "today" && day() !== today() ? weekday(day(), "long") : titles[query.pane];
  });

  // The first item contributes to its section key. Completing it may replace the next button.
  // Resolve focus in the committed view, without overriding a navigation or dialog in the meantime.
  let follow: (() => void) | undefined;
  createEffect(() => app.page(), () => {
    const next = follow;
    follow = undefined;
    next?.();
  });
  function settle(next: () => void): void { follow = next; }

  function select(card: Card, range: boolean): void {
    const old = app.selected();
    const last = old.at(-1);
    if (last && last.key.archive !== card.key.archive) {
      app.fail("Select items from a single archive.");
      return;
    }
    if (range && last) {
      const cards = groups().flatMap(group => group.items);
      const from = cards.findIndex(row => identity(row) === identity(last));
      const until = cards.findIndex(row => identity(row) === identity(card));
      if (from < 0 || until < 0) return;
      const selected = new Map(old.map(row => [identity(row), row]));
      for (const row of cards.slice(Math.min(from, until), Math.max(from, until) + 1)) {
        if (row.editable && !row.trashed && row.key.archive === card.key.archive) selected.set(identity(row), row);
      }
      app.setSelected([...selected.values()]);
    } else {
      const other = old.filter(row => identity(row) !== identity(card));
      app.setSelected(other.length !== old.length ? other : [...old, card]);
    }
  }

  return <div class={["agenda", { "rail-open": !journal() && timeline(), journal: journal() }]}>
    <section class="list-view">
      <div class="heading">
        <div>
          <h1>{heading()}</h1>
          <Show when={dayView()}><p>{dateOf(day()).toLocaleDateString(undefined, { weekday: "long", month: "long", day: "numeric", year: "numeric" })}</p></Show>
        </div>
        <div class="push" />
        <Show when={!journal()}><button class="rail-toggle" aria-pressed={timeline() ? "true" : "false"} onClick={() => setTimeline(!timeline())}>
          <Icon name={Clock3} />Timeline
        </button></Show>
        <Show when={dayView()}>
          <button class="square" aria-label="Previous week" onClick={() => app.filter({ date: shift(day(), -7) })}><Icon name={ChevronLeft}/></button>
          <button class="quiet" aria-label="Jump to today" onClick={() => app.filter({ date: today() })}>Today</button>
          <button class="square" aria-label="Next week" onClick={() => app.filter({ date: shift(day(), 7) })}><Icon name={ChevronRight}/></button>
        </Show>
      </div>
      <Show when={journal() || app.query().pane === "history"}><HistoryMode /></Show>
      <Show when={app.query().only} keyed>{only => <div class="notice">
        <button class="quiet" onClick={() => { app.filter({ pane: "insights", only }); void navigate("/insights"); }}>
          <Icon name={ChevronLeft} />Check-ins
        </button>
        <button class="outline" onClick={() => app.filter({ only: null })}>Show all tasks</button>
      </div>}</Show>
      <Show when={dayView()}>
        <div class="week" role="group" aria-label="Choose day">
          <For each={week(day(), startDay())}>{date => <button aria-pressed={date === day() ? "true" : "false"} aria-label={date}
            class={{ current: date === today() }} onClick={() => app.filter({ date })}>
            <span>{weekday(date)}</span><strong>{dateOf(date).getDate()}</strong>
          </button>}</For>
        </div>
      </Show>
      <Show when={journal()}><DayHistory /></Show>
      <Show when={!journal()}>
      <Show when={!app.readonly && app.page()?.travel} keyed>{proposal => {
        const decide = (apply: boolean) => app.mutate(() => app.client.request("travel", { request: proposal.request, apply }),
          { text: apply ? "Future schedule moved" : "Kept original time zone" });
        return <article class="journey">
          <strong>{proposal.title}</strong>
          <p>Move from {proposal.previous} to {proposal.request.zone}? Next local time · {new Date(proposal.request.next_ms)
            .toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" })}</p>
          <button class="quiet" onClick={() => void decide(false)}>Keep zone</button>
          <button class="primary" onClick={() => void decide(true)}>Move future times</button>
        </article>;
      }}</Show>
      <Show when={app.selected().length}><Bulk /></Show>
      <Show when={app.page()} fallback={<p class="muted">{app.busy() ? "Reading local tasks…" : "Unable to load this view."}</p>}>
        <Show when={groups().length} fallback={
          <div class="empty">
            <Icon name={CircleCheckBig} size={32} /><h2>{app.page()?.empty?.title ?? "No items"}</h2>
            <p class="muted">{app.page()?.empty?.detail}</p>
            <Show when={!app.readonly && app.page()?.empty?.offer_creation}>
              <button class="outline" onClick={() => void app.open(undefined, "Chore")}><Icon name={Repeat2} />Add chore</button>
            </Show>
          </div>}>
          <For each={groups()} keyed={g => g.title + '/' + (g.items[0] ? identity(g.items[0]) : '')}>{group =>
            <section class="task-group">
              <div class="group-title"><h2>{group().title}</h2><span class="count">{group().items.length}</span>
                <div class="push" />
                <Show when={!app.readonly && app.query().pane !== "trash"}>
                  <button class="quiet" aria-pressed={app.selecting() ? "true" : "false"} onClick={() => app.choose(!app.selecting())}>
                    <Icon name={ListChecks} size={16} />{app.selecting() ? "Cancel" : "Select"}
                  </button>
                  <Show when={group().create} keyed>{creation =>
                    <button class="square" aria-label={creation === "Chore" ? "Add chore" : "New task"}
                      onClick={() => void app.open(undefined, creation)}><Icon name={Plus} /></button>
                  }</Show>
                </Show>
              </div>
              <ul class="task-list" aria-busy={app.busy() ? "true" : "false"}>
                <For each={group().items} keyed={identity}>{row =>
                  <TaskRow card={row()} archive={archiveName(row().key.archive) ?? ""}
                    select={select} settle={settle} />
                }</For>
              </ul>
            </section>
          }</For>
        </Show>
      </Show>
      <Show when={finished().length}>
        <details class="finished">
          <summary>{day() === today() ? "Done today" : "Done on this day"} · {finished().length}{app.page()?.condensed ? "+" : ""}</summary>
          <For each={finished()}>{tick =>
            <button class="tick-item" onClick={() => void app.open(tick.key)}>
              <time datetime={tick.when}>{displayClock(tick.when)}</time>
              <Icon name={CircleCheckBig} size={16} />{tick.label}
            </button>
          }</For>
          <Show when={app.page()?.condensed}><p class="muted">Showing recent activity. Narrow your filter for more detail.</p></Show>
        </details>
      </Show>
      <div class="pager">
        <Show when={app.query().after}><button onClick={() => app.trail().length ? app.turn(false) : app.filter({})}>
          <Icon name={ChevronLeft} />Previous
        </button></Show>
        <Show when={!app.readonly && app.query().pane !== "trash"}>
          <button class="add-row" onClick={() => void app.open()}><Icon name={Plus} />Add a task</button>
        </Show>
        <Show when={app.page()?.next}><button onClick={() => app.turn(true)}>More<Icon name={ChevronRight} /></button></Show>
      </div>
      </Show>
    </section>
    <Show when={!journal()}><Timeline close={() => setTimeline(false)} /></Show>
    <Show when={app.snooze()} keyed>{at => <Snooze at={at} close={() => app.setSnooze(undefined)} />}</Show>
  </div>;
}

function TaskRow(props: { card: Card; archive: string; settle: (next: () => void) => void; select: (card: Card, range: boolean) => void }) {
  const app = useWorkspace();
  const navigate = useNavigate();
  const row = () => props.card;
  const selected = () => app.selected().some(card => identity(card) === identity(row()));
  const canEdit = () => !app.readonly && row().editable && !row().trashed;
  const sameArchive = () => !app.selected().length || app.selected()[0]?.key.archive === row().key.archive;
  const canAct = () => !app.readonly && !row().trashed && (row().scheduled ? !!row().next?.eligible : row().editable);
  const checked = () => row().scheduled ? !row().next && row().summary.done + row().early > 0 : row().completed;
  const description = () => row().scheduled ? checked() ? "Checked in" : "Check in" : checked() ? "Reopen" : "Complete";
  let container: HTMLLIElement | undefined;

  function toggle(): void {
    const card = row();
    if (!canAct() || app.selecting() || app.busy()) return;
    const before = app.page();
    const query = app.query();
    const source = container;
    const buttons = Array.from(document.querySelectorAll<HTMLButtonElement>(".row-open"));
    const index = buttons.findIndex(button => container?.contains(button));
    const target = (buttons[index + 1] ?? buttons[index - 1])?.id;
    function advance(): void {
      const active = document.activeElement;
      if (app.query() !== query || app.selecting() || document.querySelector("dialog[open]") ||
        (active !== document.body && !source?.contains(active))) return;
      const next = target ? document.getElementById(target) : null;
      (next ?? document.querySelector<HTMLElement>(".finished summary, .add-row"))?.focus();
    }
    const saving = card.scheduled && card.next ? app.act(card.next, { type: "done", amount: card.amount })
      : app.patch([card], { type: "status", value: card.completed ? "open" : "completed" });
    void saving.then(saved => {
      if (!saved) return;
      if (before !== app.page()) advance();
      else props.settle(advance);
    });
  }

  function move(event: KeyboardEvent): void {
    if (event.isComposing || event.metaKey || event.ctrlKey || event.altKey) return;
    if (event.key === "Enter" && event.repeat) { event.preventDefault(); return; }
    if (event.key === " ") {
      event.preventDefault();
      if (event.repeat) return;
      if (app.selecting() || event.shiftKey) {
        if (canEdit()) props.select(row(), event.shiftKey);
      } else toggle();
      return;
    }
    if (event.key !== "ArrowUp" && event.key !== "ArrowDown") return;
    event.preventDefault();
    const buttons = Array.from(document.querySelectorAll<HTMLButtonElement>(".row-open"));
    const index = buttons.findIndex(button => container?.contains(button));
    buttons[index + (event.key === "ArrowUp" ? -1 : 1)]?.focus();
  }

  return <li class={["task", { selected: selected(), completed: checked() }]} ref={el => { container = el; }}>
    <Show when={app.selecting()} fallback={
      <button class="tick" aria-label={description() + " " + row().title} disabled={!canAct()} onClick={toggle}>
        <span><Show when={checked()}><Icon name={Check} size={14} /></Show></span>
      </button>}>
      <input type="checkbox" checked={selected()} disabled={!canEdit() || !sameArchive()} aria-label={"Select " + row().title}
        onClick={e => props.select(row(), e.shiftKey)} />
    </Show>
    <button class="row-open" id={`entry-${row().key.archive}-${row().key.item}`} title={row().title} onKeyDown={move}
      onClick={e => (app.selecting() || e.shiftKey) && canEdit() ? props.select(row(), e.shiftKey) : void app.open(row().key)}>
      <span class="title-line">
        <Show when={row().icon}><span class="glyph">{row().icon}</span></Show>
        <span class="ellipsis">{row().title}</span>
      </span>
      <span class="task-context">
        <Show when={row().status !== "open"}><span>{row().status}</span></Show>
        <span>{props.archive}</span>
        <Show when={row().next} fallback={
          <Show when={row().due} keyed>{date => <span class={{ overdue: date < today() && !row().completed }}>{displayDay(date)}</span>}</Show>
        }>{slot => <span class="time">{slot().outcome?.type === "snooze" ?
          displayClock((slot().outcome as { until: string }).until) : displayClock(slot().slot.when)}</span>}</Show>
      </span>
    </button>
    <Show when={!app.selecting() && row().recurring && !row().trashed}>
      <button class="square" title="Chore check-ins" aria-label={"Chore check-ins for " + row().title} onClick={() => {
        app.filter({ pane: "insights", only: row().key });
        void navigate("/insights");
      }}><Icon name={Repeat2} size={16} /></button>
    </Show>
    <Show when={canAct() && !app.selecting() && row().next}>{slot =>
      <button title="Snooze…" aria-label={"Snooze " + row().title} class="square snooze"
        onClick={() => app.setSnooze(slot())}>
        <Icon name={CalendarClock} size={16} />
      </button>
    }</Show>
  </li>;
}
