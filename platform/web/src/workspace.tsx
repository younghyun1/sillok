import { createContext, createEffect, createSignal, lazy, Loading, onSettled, Show, useContext } from "solid-js";
import { createRouter, hashHistory } from "@solidjs/router";
import type { Client } from "./client.ts";
import { focusList, retainRow, sizes, type Turn } from "./paging.ts";
import { firstPage, initialOutline } from "./hierarchy.ts";
import { preferences } from "./preferences.ts";
import type { Card, Creation, Draft, Occasion, Outcome, Outline, Page, Patch, Query, Ref, State } from "./model.ts";
import { civil, initial, nowTime, today, zone } from "./calendar.ts";
import { demo } from "./messages.ts";
import { explain } from "./ui.tsx";
import { service } from "./sync-summary.ts";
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
  client: Client; initial: State; readonly: boolean; until: number | undefined; unavailable: boolean;
  restrict: (state: State) => void;
  lock: (reason?: string, broadcast?: boolean) => void;
};
type Toast = { text: string; undo?: () => Promise<unknown>; failed?: boolean };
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
  const [refresh, setRefresh] = createSignal(0);
  const [saved, setSaved] = createSignal<Draft>();
  const [selected, setSelected] = createSignal<Card[]>([]);
  const [choosing, setChoosing] = createSignal(false);
  const selecting = () => choosing() || selected().length > 0;
  function choose(enabled: boolean): void {
    setSelected([]);
    setChoosing(enabled);
  }
  const [chorePage, setChorePage] = createSignal(1);
  let loadedQuery: Query | undefined;
  let moving = false;
  type Position = { query: Query; choosing: boolean; selected: Pick<Card, "key" | "version">[]; scroll: number; focus?: string };
  let pending: Position | undefined;
  function bookmark(scroll: number, focus?: string) {
    const saved: Position = { query: query(), choosing: choosing(), selected: selected().map(({ key, version }) => ({ key, version })),
      scroll, ...(focus ? { focus } : {}) };
    return () => {
      moving = false;
      pending = saved;
      choose(saved.choosing);
      setQuery({ ...saved.query });
    };
  }
  const key = (item: string) => () => ({ archive: state().personal, item });
  const prefKey = key("15508459-1b2c-4511-90fb-41125051868a");
  const { prefs, loaded, appearance, loadPreferences } = preferences(client, prefKey, props.readonly, fail);
  const draftKey = key("5a5f6752-0902-478d-a44e-401ce4756772");
  let toastTimer: ReturnType<typeof setTimeout> | undefined;
  let lastDay = today();
  let revision = 0;
  let committing = false;
  let request = 0;
  const sync = service(client, !demo && !props.readonly, refresh, state, fail);
  const reload = () => setRefresh(value => value + 1);

  function say(value: Toast): void {
    clearTimeout(toastTimer);
    setToast(value);
    if (!value.failed) toastTimer = setTimeout(() => setToast(undefined), 8_000);
  }
  function fail(error: unknown): void { say({ text: explain(error), failed: true }); }

  async function snapshot(input: Query): Promise<void> {
    const number = ++revision;
    const origin = document.activeElement;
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
      const view = await client.request("page", { ...input, number: input.number ?? 1 });
      if (number !== revision) return;
      if (latest.generation !== view.generation) { reload(); return; }
      if (input !== query()) return;
      const retain = input === loadedQuery && !moving && !pending ? retainRow() : undefined;
      loadedQuery = input;
      if (prior.personal === latest.work && prior.work === latest.personal)
        say({ text: "Verified Work history. Work and Personal are now in their matching slots." });
      setState(latest);
      setPage(view);
      if (retain) requestAnimationFrame(() => { if (number === revision) retain(); });
      if (view.pagination && view.pagination.number !== (input.number ?? 1)) {
        setQuery({ ...input, number: view.pagination.number });
      }
      if (moving) {
        moving = false;
        focusList(() => number === revision, origin);
      }
      const restore = pending;
      if (restore) {
        pending = undefined;
        setSelected(view.items.filter(row => restore.selected.some(card =>
          row.key.archive === card.key.archive && row.key.item === card.key.item && row.version === card.version)));
        focusList(() => number === revision, origin, restore);
        return;
      }
      setSelected(old => old.filter(card => view.items.some(row =>
        row.key.archive === card.key.archive && row.key.item === card.key.item && row.version === card.version)));
    } catch (error) {
      if (number === revision) {
        if ((moving || pending) && loadedQuery) setQuery(loadedQuery);
        else setPage(undefined);
        pending = undefined;
        moving = false;
        fail(error);
      }
    } finally {
      if (number === revision) setBusy(false);
    }
  }

  function filter(input: Partial<Query>, flat = (input.pane ?? query().pane) === "today" ? prefs().flatToday : prefs().flatList): void {
    pending = undefined;
    if (input.archive !== undefined || input.pane !== undefined) input = { only: null, ...input };
    if (input.only !== undefined && input.only !== query().only) setPage(undefined);
    choose(false);
    moving = false;
    if (input.archive !== undefined || input.text !== undefined || input.category !== undefined ||
        input.view !== undefined || input.parent !== undefined) setChorePage(1);
    setQuery(old => firstPage(old, input, flat));
  }

  function disclose(outline: Outline, fallback?: string): void {
    if (!query().outline || query() !== loadedQuery || selecting() || busy() || form() || moving) return;
    const focus = document.activeElement?.id || fallback;
    const scroll = document.getElementById("content")?.scrollTop ?? 0;
    pending = { query: query(), choosing: false, selected: [], scroll, ...(focus ? { focus } : {}) };
    setQuery(old => ({ ...old, outline }));
  }

  function jump(number: number, limit = query().limit): boolean {
    const input = query();
    const position = page()?.pagination;
    if (!position || input !== loadedQuery || busy() || selecting() || input.pane === "insights" || form() || moving) return false;
    if (!Number.isSafeInteger(number) || number < 1 || number > position.pages || !sizes.includes(limit) ||
        (number === position.number && limit === input.limit)) return false;
    pending = undefined;
    moving = true;
    setQuery({ ...input, after: null, number, limit, outline: input.outline ? initialOutline(input.pane) : null });
    return true;
  }

  function turn(action: Turn): boolean {
    const current = page()?.pagination?.number ?? 1;
    if (typeof action === "number") return jump(1, action);
    return jump(action === "first" ? 1 : current + (action === "next" ? 1 : -1));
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
    await client.request("draft", { key: draftKey(), content: draft ? JSON.stringify(draft) : "" });
    setSaved(draft);
  }

  // Resolve the saved layout before the first page, without flashing a flat list first.
  const [ready, setReady] = createSignal(false);
  createEffect(() => ({ input: query(), version: refresh(), ready: ready() }), value => {
    if (value.ready) void snapshot(value.input);
  });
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
    void client.request("resume", draftKey()).then(d => { if (d) setSaved(JSON.parse(d.content) as Draft); }).catch(fail);
    if (props.unavailable) fail("unlock_unavailable");
    void loadPreferences().then(() => {
      filter({});
      setReady(true);
    });
    return () => {
      ++revision;
      ++request;
      clearTimeout(toastTimer);
      document.removeEventListener("visibilitychange", resume);
    };
  });

  return { client, sync, foreground, readonly: props.readonly, until: props.until, lock: props.lock, session, refresh, reload, state, page, busy,
    range, setRange, through, setThrough,
    query, filter, turn, jump, disclose, chorePage, setChorePage, bookmark, toast, say, fail, dismiss: () => setToast(undefined), selected, setSelected, selecting, choose,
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
