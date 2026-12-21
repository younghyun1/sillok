import { createContext, createEffect, createSignal, lazy, Loading, onSettled, Show, useContext } from "solid-js";
import { createRouter, hashHistory } from "@solidjs/router";
import type { Client } from "./client.ts";
import { advance, back, firstPage, focusList, sizes, type Trail, type Turn } from "./paging.ts";
import type { Cursor, Card, Creation, Draft, Occasion, Outcome, Page, Patch, Query, Ref, State } from "./model.ts";
import { civil, initial, nowTime, today, zone } from "./calendar.ts";
import { demo } from "./messages.ts";
import { explain } from "./ui.tsx";
import { Frame } from "./frame.tsx";
import { Agenda } from "./agenda.tsx";

const Editor = lazy(() => import("./editor.tsx"));
const ArchiveManager = lazy(() => import("./archive.tsx"));
const Settings = lazy(() => import("./settings.tsx"));
const Insights = lazy(() => import("./insights.tsx"));
const Router = createRouter({ history: hashHistory(), routes: [
  { path: "/settings", component: Settings }, { path: "/insights", component: Insights },
  { path: "*all", component: Agenda },
] });

export type SessionProps = {
  client: Client; initial: State; readonly: boolean;
  restrict: (state: State) => void;
  lock: (reason?: string, broadcast?: boolean) => void;
};
type Toast = { text: string; undo?: () => Promise<unknown>; failed?: boolean };
type Theme = "system" | "dark" | "light" | "contrast";
type Preferences = { theme: Theme; compact: boolean; reduce: boolean; quiet: boolean };
const defaults: Preferences = { theme: "system", compact: false, reduce: false, quiet: false };
const Context = createContext<ReturnType<typeof createWorkspace>>();
export const useWorkspace = () => useContext(Context);

function createWorkspace(props: SessionProps) {
  const client = props.client;
  const [state, setState] = createSignal(props.initial);
  const [query, setQuery] = createSignal(initial());
  // The calendar survives a day drill-down but never outlives the unlocked session.
  const [range, setRange] = createSignal(91);
  const [through, setThrough] = createSignal(today());
  const [page, setPage] = createSignal<Page>();
  const [snooze, setSnooze] = createSignal<Occasion>();
  const [busy, setBusy] = createSignal(false);
  const [toast, setToast] = createSignal<Toast>();
  const [session, setSession] = createSignal(demo ? "example" : props.readonly ? "read_only" : "local");
  const [form, setForm] = createSignal<Draft>();
  const [manager, setManager] = createSignal(false);
  const [loaded, setLoaded] = createSignal(false);
  const [prefs, setPrefs] = createSignal<Preferences>(defaults);
  const [refresh, setRefresh] = createSignal(0);
  const [saved, setSaved] = createSignal<Draft>();
  const [selected, setSelected] = createSignal<Card[]>([]);
  const [choosing, setChoosing] = createSignal(false);
  const selecting = () => choosing() || selected().length > 0;
  function choose(enabled: boolean): void {
    setSelected([]);
    setChoosing(enabled);
  }
  const [trail, setTrail] = createSignal(firstPage<Cursor>());
  const [chorePage, setChorePage] = createSignal(1);
  let loadedQuery: Query | undefined;
  let moving = false;
  let recovering = false;
  type Position = { query: Query; choosing: boolean; trail: Trail<Cursor>; selected: Pick<Card, "key" | "version">[]; scroll: number; focus?: string };
  let pending: Position | undefined;
  function bookmark(scroll: number, focus?: string) {
    const saved: Position = { query: query(), choosing: choosing(), trail: trail(), selected: selected().map(({ key, version }) => ({ key, version })),
      scroll, ...(focus ? { focus } : {}) };
    return () => {
      moving = recovering = false;
      pending = saved;
      choose(saved.choosing);
      setTrail(saved.trail);
      setQuery({ ...saved.query });
    };
  }
  const key = (item: string) => ({ archive: props.initial.personal, item });
  const prefKey = key("15508459-1b2c-4511-90fb-41125051868a");
  const draftKey = key("5a5f6752-0902-478d-a44e-401ce4756772");
  let toastTimer: ReturnType<typeof setTimeout> | undefined;
  let lastDay = today();
  let revision = 0;
  let committing = false;
  let request = 0;
  const reload = () => setRefresh(value => value + 1);

  function say(value: Toast): void {
    clearTimeout(toastTimer);
    setToast(value);
    if (!value.failed) toastTimer = setTimeout(() => setToast(undefined), 8_000);
  }
  function fail(error: unknown): void { say({ text: explain(error), failed: true }); }

  async function snapshot(input: Query): Promise<void> {
    const number = ++revision;
    setBusy(true);
    try {
      const latest = await client.request("state", undefined);
      if (number !== revision) return;
      const prior = state();
      // Drop editor drafts, query history, pending invites and undo closures together, even if the old query is now denied.
      if (prior.account !== latest.account || prior.device !== latest.device || prior.profile !== latest.profile ||
        prior.archives.some(old => !latest.archives.some(a =>
          a.scope.archive === old.scope.archive && a.scope.stream === old.scope.stream && a.role === old.role))) {
        ++revision;
        ++request;
        props.restrict(latest);
        return;
      }
      const view = await client.request("page", input);
      if (number !== revision) return;
      if (latest.generation !== view.generation) { reload(); return; }
      if (input !== query()) return;
      if (input.after && !view.next && !view.items.length && !view.timeline.length) {
        // A sync or a local edit removed the final row. Try one page back, then return to the start.
        const previous = recovering ? null : trail().previous.at(-1) ?? null;
        setTrail(previous ? back(trail()) : firstPage<Cursor>());
        recovering = true;
        setQuery({ ...input, after: previous });
        return;
      }
      recovering = false;
      loadedQuery = input;
      setState(latest);
      setPage(view);
      if (moving) {
        moving = false;
        focusList(() => number === revision);
      }
      const restore = pending;
      if (restore) {
        pending = undefined;
        setSelected(view.items.filter(row => restore.selected.some(card =>
          row.key.archive === card.key.archive && row.key.item === card.key.item && row.version === card.version)));
        focusList(() => number === revision, restore);
        return;
      }
      setSelected(old => old.filter(card => view.items.some(row =>
        row.key.archive === card.key.archive && row.key.item === card.key.item && row.version === card.version)));
    } catch (error) {
      if (number === revision) { moving = false; setPage(undefined); fail(error); }
    } finally {
      if (number === revision) setBusy(false);
    }
  }

  function filter(input: Partial<Query>): void {
    pending = undefined;
    if (input.archive !== undefined || input.pane !== undefined) input = { only: null, ...input };
    if (input.only !== undefined && input.only !== query().only) setPage(undefined);
    choose(false);
    moving = recovering = false;
    setTrail(firstPage<Cursor>());
    if (input.archive !== undefined || input.text !== undefined || input.category !== undefined ||
        input.view !== undefined || input.parent !== undefined) setChorePage(1);
    setQuery(old => ({ ...old, ...input, after: null }));
  }

  function turn(action: Turn): boolean {
    const input = query();
    if (!page() || input !== loadedQuery || busy() || selecting() || input.pane === "insights" || form() || moving) return false;
    const prior = trail();
    const after = action === "next" ? page()?.next : action === "previous" ? prior.previous.at(-1) : null;
    if (after === undefined || (action === "next" && !after)) return false;
    if (typeof action === "number" && (!sizes.includes(action) || action === input.limit)) return false;
    pending = undefined;
    moving = true;
    setTrail(action === "next" ? advance(prior, input.after) : action === "previous" ? back(prior) : firstPage<Cursor>());
    setQuery({ ...input, after, limit: typeof action === "number" ? action : input.limit });
    return true;
  }

  async function open(key?: Ref, creation: Creation = "Task", archive?: string): Promise<void> {
    const latest = ++request;
    const date = query().date;
    const start = new Date(Date.now() + 3600_000);
    try {
      const draft = await client.call("open", {
        item: key?.item ?? null, archive: key?.archive ?? archive ?? query().archive ?? state().personal,
        creation, date: date === today() && creation === "Chore" ? civil(start) : date,
        time: nowTime(start), zone: zone(),
      });
      if (latest === request) setForm(draft);
    } catch (error) { fail(error); }
  }


  async function mutate(action: () => Promise<unknown>, success: Toast): Promise<boolean> {
    if (committing || props.readonly) return false;
    committing = true;
    try {
      await action();
      say(success);
      reload();
      return true;
    } catch (error) {
      fail(error);
      return false;
    } finally { committing = false; }
  }

  function act(occasion: Occasion, outcome: Outcome): Promise<boolean> {
    const id = crypto.randomUUID();
    const undo = () => client.request("act", { id: crypto.randomUUID(), occasion, outcome: { type: "undo" }, supersedes: id });
    const labels = { done: "Recorded", skip: "Skipped once", snooze: "Snoozed", undo: "Undone" };
    const previous = outcome.type === "undo" ? occasion.action : null;
    return mutate(() => client.request("act", { id, occasion, outcome, supersedes: previous }),
      outcome.type === "undo" ? { text: labels.undo } : { text: labels[outcome.type], undo });
  }

  function patch(cards: Card[], action: Patch): Promise<boolean> {
    const first = cards[0];
    if (!first || cards.some(card => !card.editable || card.key.archive !== first.key.archive)) {
      fail("Select editable items from one archive.");
      return Promise.resolve(false);
    }
    const archive = first.key.archive;
    const targets = cards.map(card => ({ item: card.key.item, base: card.version, id: crypto.randomUUID() }));
    const undo = () => client.request("patch", { archive,
      targets: targets.map(row => ({ item: row.item, base: row.id, id: crypto.randomUUID() })),
      action: { type: "status", value: first.status } });
    const message: Toast = action.type === "status" && cards.every(card => card.status === first.status)
      ? { text: action.value === "completed" ? "Completed" : "Status updated", undo }
      : { text: "Updated " + cards.length + (cards.length === 1 ? " item" : " items") };
    return mutate(() => client.request("patch", { archive, targets, action }), message);
  }

  async function saveDraft(draft?: Draft): Promise<void> {
    if (props.readonly) return;
    await client.request("draft", { key: draftKey, content: draft ? JSON.stringify(draft) : "" });
    setSaved(draft);
  }

  function appearance(next: Preferences): void {
    setPrefs(next);
    if (!props.readonly) void client.request("draft", { key: prefKey, content: JSON.stringify(next) }).catch(fail);
  }

  createEffect(() => ({ input: query(), version: refresh() }), ({ input }) => { void snapshot(input); });
  // Recompute a visible schedule on the next slot or local midnight. Hidden tabs have no view timer.
  const [foreground, setForeground] = createSignal(!document.hidden);
  function clock(): void {
    const day = today();
    const previous = lastDay;
    lastDay = day;
    if (through() === previous && previous !== day) setThrough(day);
    const current = query();
    const nextDate = current.pane === "today" && current.date === previous ? day : current.date;
    const name = zone();
    if (name !== current.zone || nextDate !== current.date) filter({ zone: name, date: nextDate });
    else reload();
  }
  createEffect(() => [foreground(), page()?.refresh_ms] as const, ([visible, change]) => {
    if (!visible) return;
    const next = new Date();
    next.setHours(24, 0, 0, 0);
    const timer = setTimeout(clock, Math.max(5, Math.min(next.getTime(), change ?? Infinity) - Date.now()));
    return () => clearTimeout(timer);
  });

  onSettled(() => {
    const resume = () => { setForeground(!document.hidden); if (!document.hidden) clock(); };
    document.addEventListener("visibilitychange", resume);
    client.update = reload;
    client.status = setSession;
    void client.request("resume", draftKey).then(d => { if (d) setSaved(JSON.parse(d.content) as Draft); }).catch(fail);
    void client.request("resume", prefKey).then(d => {
      if (d) setPrefs({ ...defaults, ...JSON.parse(d.content) as Preferences });
      setLoaded(true);
    }).catch(fail);
    return () => {
      ++revision;
      ++request;
      clearTimeout(toastTimer);
      document.removeEventListener("visibilitychange", resume);
    };
  });

  return { client, foreground, readonly: props.readonly, lock: props.lock, session, refresh, reload, state, page, busy,
    range, setRange, through, setThrough,
    query, filter, turn, trail, chorePage, setChorePage, bookmark, toast, say, fail, dismiss: () => setToast(undefined), selected, setSelected, selecting, choose,
    act, snooze, setSnooze, patch, mutate, manager, setManager, loaded, prefs, appearance, form, setForm, saved, saveDraft, open };
}

export function Workspace(props: SessionProps) {
  const context = createWorkspace(props);
  return <Context value={context}>
    <Router>{outlet => <Frame>
      <Loading fallback={<p role="status">Opening view…</p>}>{outlet.children}</Loading>
      <Loading>
        <Show when={context.form()} keyed>{draft => <Editor draft={draft} />}</Show>
        <Show when={context.manager()}><ArchiveManager /></Show>
      </Loading>
    </Frame>}</Router>
  </Context>;
}
