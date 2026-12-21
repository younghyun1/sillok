import { createEffect, createMemo, createSignal, For, Show } from "solid-js";
import { useNavigate } from "@solidjs/router";
import { ChevronLeft, CircleCheckBig, Clock3, ListChecks, Plus, Repeat2 } from "lucide";
import { dateOf, displayClock, today, weekday } from "./calendar.ts";
import type { Card, Pane } from "./model.ts";
import { useWorkspace } from "./workspace.tsx";
import { Icon } from "./ui.tsx";
import { Timeline } from "./timeline.tsx";
import { Snooze } from "./snooze.tsx";
import { DayHistory, HistoryMode } from "./journal.tsx";
import { ListPager } from "./pager.tsx";
import { WeekStrip } from "./dates.tsx";
import { TaskRow, identity } from "./task-row.tsx";
import { ListLayout } from "./outline.tsx";
import { Bulk } from "./bulk.tsx";

const titles: Record<Pane, string> = {
  today: "Today", inbox: "Inbox", upcoming: "Upcoming", all: "All tasks", history: "History", journal: "History",
  trash: "Trash", insights: "Insights", search: "Search",
};
type Section = { title: string; items: Card[]; create?: "Task" | "Chore" };

export function Agenda() {
  const app = useWorkspace();
  const navigate = useNavigate();
  const [timeline, setTimeline] = createSignal(!!app.query().only);
  const day = () => app.query().date;
  const journal = () => app.query().pane === "journal";
  const dayView = () => app.query().pane === "today" || journal();
  const calendar = () => dayView() || app.query().pane === "upcoming";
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
    const title = cards[0]?.node ? "Top-level" : app.query().pane === "trash" ? "Retracted items" : "Items";
    return cards.length ? [{ title, items: cards }] : [];
  });
  function count(group: Section): string {
    const page = app.page()?.pagination;
    const roots = group.items.reduce((total, card) => total + (card.node?.depth ? 0 : 1), 0);
    if (!page || page.pages < 2 || dayView() || groups().length !== 1 || group.items[0]?.section)
      return String(roots);
    const offset = (page.number - 1) * app.query().limit;
    return (offset + 1) + "–" + (offset + roots) + " of " + page.total;
  }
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
      if (selected.size > 128) { app.fail("Select up to 128 items at a time."); return; }
      app.setSelected([...selected.values()]);
    } else {
      const other = old.filter(row => identity(row) !== identity(card));
      if (other.length >= 128) { app.fail("Select up to 128 items at a time."); return; }
      app.setSelected(other.length !== old.length ? other : [...old, card]);
    }
  }

  return <div class={["agenda", { "rail-open": !journal() && timeline(), journal: journal() }]}>
    <section class="list-view">
      <div class="heading">
        <div>
          <h1>{heading()}</h1>
          <Show when={calendar()}><p>{dateOf(day()).toLocaleDateString(undefined, { weekday: "long", month: "long", day: "numeric", year: "numeric" })}</p></Show>
        </div>
        <div class="push" />
        <ListLayout />
        <Show when={!journal()}><button class="rail-toggle" aria-pressed={timeline() ? "true" : "false"} onClick={() => setTimeline(!timeline())}>
          <Icon name={Clock3} />Timeline
        </button></Show>
      </div>
      <Show when={journal() || app.query().pane === "history"}><HistoryMode /></Show>
      <Show when={app.query().only} keyed>{only => <div class="notice">
        <button class="quiet" onClick={() => { app.filter({ pane: "insights", only }); void navigate("/insights"); }}>
          <Icon name={ChevronLeft} />Check-ins
        </button>
        <button class="outline" onClick={() => app.filter({ only: null })}>Show all tasks</button>
      </div>}</Show>
      <Show when={calendar()}><WeekStrip /></Show>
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
            <Show when={(app.query().pane === "today" || app.query().pane === "all") && !app.query().view &&
              !app.query().parent && !app.query().only && !app.query().text}>
              <button class="outline" onClick={() => app.filter({ pane: "history" })}>Browse all items including completed</button>
            </Show>
            <Show when={!app.readonly && app.page()?.empty?.offer_creation}>
              <button class="outline" onClick={() => void app.open(undefined, "Chore")}><Icon name={Repeat2} />Add chore</button>
            </Show>
          </div>}>
          <For each={groups()} keyed={g => g.title}>{group =>
            <section class="task-group">
              <div class="group-title"><h2>{group().title}</h2><span class="count">{count(group())}</span>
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
      <Show when={!app.readonly && app.query().pane !== "trash"}>
        <button class="add-row" onClick={() => void app.open()}><Icon name={Plus} />Add a task</button>
      </Show>
      </Show>
      <ListPager />
    </section>
    <Show when={!journal()}><Timeline close={() => setTimeline(false)} /></Show>
    <Show when={app.snooze()} keyed>{at => <Snooze at={at} close={() => app.setSnooze(undefined)} />}</Show>
  </div>;
}
