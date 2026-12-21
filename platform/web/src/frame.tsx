import { createSignal, For, onSettled, Show, type Element } from "solid-js";
import { useLocation, useNavigate } from "@solidjs/router";
import { Archive, CalendarDays, CalendarRange, ChartNoAxesCombined, CheckCheck, ChevronRight, History, Inbox,
  ListFilter, Lock, Menu, Plus, Search, Settings2, Trash2, X, type IconNode } from "lucide";
import { useWorkspace } from "./workspace.tsx";
import { Icon, Mark } from "./ui.tsx";
import { Reviews } from "./reviews.tsx";
import { Reminders } from "./reminders.tsx";
import { demo } from "./messages.ts";
import { today } from "./calendar.ts";
import type { Pane, Query } from "./model.ts";

const navigation: [Pane, string, IconNode][] = [
  ["today", "Today", CalendarDays], ["inbox", "Inbox", Inbox], ["upcoming", "Upcoming", CalendarRange],
  ["all", "All tasks", CheckCheck], ["journal", "History", History], ["insights", "Insights", ChartNoAxesCombined],
];
const labels: Record<string, string> = {
  local: "On this device", example: "Example data", read_only: "Read only", offline: "Offline · changes queued",
  sse: "Live · SSE", quic: "Live · WebTransport", sign_in_required: "Sign in required", unsupported_transport: "Transport unavailable",
};

export function Frame(props: { children: Element }) {
  const app = useWorkspace();
  const location = useLocation();
  const navigate = useNavigate();
  const [drawer, setDrawer] = createSignal(false);
  const [searching, setSearching] = createSignal(false);
  const [input, setInput] = createSignal("");
  let toggle: HTMLButtonElement | undefined;
  let closeMenu: HTMLButtonElement | undefined;
  let restore: (() => void) | undefined;
  let search: HTMLInputElement | undefined;
  let searchTimer: ReturnType<typeof setTimeout> | undefined;
  const selected = () => location.pathname === "/settings" ? "settings" :
    location.pathname === "/insights" ? "insights" : app.query().pane === "history" ? "journal" : app.query().pane;

  function menu(open: boolean): void {
    setDrawer(open);
    onSettled(() => (open ? closeMenu : toggle)?.focus());
  }

  function select(pane: Pane, fields: Partial<Query> = {}): void {
    clearTimeout(searchTimer);
    restore = undefined;
    setSearching(false);
    setInput("");
    setDrawer(false);
    app.filter({ pane, date: pane === "today" ? today() : app.query().date, text: "", area: "summary",
      archive: null, category: null, view: null, parent: null, ...fields });
    void navigate(pane === "insights" ? "/insights" : "/");
  }

  function find(global: boolean): void {
    setDrawer(false);
    if (!restore) {
      const path = location.pathname;
      const active = document.activeElement;
      const reset = app.bookmark(document.getElementById("content")?.scrollTop ?? 0,
        active?.classList.contains("row-open") ? active.id : undefined);
      restore = () => { reset(); void navigate(path, { scroll: false }); };
    }
    if (global) {
      clearTimeout(searchTimer);
      app.filter({ pane: "search", text: input(), archive: null, category: null, view: null, parent: null });
      void navigate("/");
    }
    setSearching(true);
    onSettled(() => { search?.focus(); search?.select(); });
  }

  function cancelSearch(): void {
    clearTimeout(searchTimer);
    setSearching(false);
    setInput("");
    restore?.();
    restore = undefined;
  }

  function narrow(text: string): void {
    setInput(text);
    clearTimeout(searchTimer);
    searchTimer = setTimeout(() => app.filter({ text }), 125);
  }

  function shortcuts(event: KeyboardEvent): void {
    if (event.isComposing || event.defaultPrevented || document.querySelector("dialog[open]")) return;
    if (drawer()) {
      if (event.key === "Escape") { event.preventDefault(); menu(false); }
      return;
    }
    const mod = event.metaKey || event.ctrlKey;
    if (mod && !event.shiftKey && !event.altKey && event.key.toLowerCase() === "z") {
      const undo = app.toast()?.undo;
      const editing = event.target instanceof HTMLElement && event.target.closest("input,textarea,select,[contenteditable]");
      if (undo && !editing && !event.repeat && !app.busy()) {
        event.preventDefault();
        void app.mutate(undo, { text: "Undone" });
      }
      return;
    }
    if (!mod && !event.shiftKey && !event.altKey && (event.key === "PageUp" || event.key === "PageDown") &&
      location.pathname === "/" && !(event.target instanceof HTMLElement && event.target.closest("input,textarea,select,[contenteditable],.timeline"))) {
      if (app.turn(event.key === "PageDown" ? "next" : "previous")) event.preventDefault();
      return;
    }
    if (mod && ["n", "k", "f"].includes(event.key.toLowerCase())) {
      event.preventDefault();
      if (event.key.toLowerCase() === "n") { if (!event.repeat && !app.readonly) void app.open(undefined, event.shiftKey ? "Chore" : "Task"); }
      else find(event.key.toLowerCase() === "k");
    } else if (event.key === "Escape") {
      if (searching()) { cancelSearch(); }
      else app.choose(false);
    }
  }

  onSettled(() => {
    window.addEventListener("keydown", shortcuts);
    const narrow = window.matchMedia("(max-width: 67.5rem)");
    const resized = () => { if (!narrow.matches) setDrawer(false); };
    narrow.addEventListener("change", resized);
    return () => {
      narrow.removeEventListener("change", resized);
      window.removeEventListener("keydown", shortcuts);
      clearTimeout(searchTimer);
    };
  });

  return <div class={["workspace", { dense: app.page()?.compact ?? app.prefs().compact, reduced: app.prefs().reduce, "menu-open": drawer() }]}
    data-theme={app.prefs().theme}>
    <a inert={drawer()} class="skip" href="#content" onClick={e => { e.preventDefault(); document.getElementById("content")?.focus(); }}>Skip to content</a>
    <Show when={drawer()}><button aria-label="Close menu" tabindex={-1} class="scrim" onClick={() => menu(false)} /></Show>
    <aside class="nav" id="workspace-navigation" aria-label="Workspace" role={drawer() ? "dialog" : undefined} aria-modal={drawer() ? "true" : undefined}>
      <div class="brand-line">
        <Mark />
        <button class="square drawer-toggle" ref={el => { closeMenu = el; }} aria-label="Close navigation" onClick={() => menu(false)}><Icon name={X} /></button>
      </div>
      <button class="find" onClick={() => find(true)}><Icon name={Search} />Search <kbd>{/Mac/.test(navigator.platform) ? "⌘K" : "Ctrl K"}</kbd></button>
      <nav aria-label="Views">
        <For each={navigation}>{([pane, label, icon]) =>
          <button class={["nav-item", { chosen: selected() === pane && !app.query().view }]}
            aria-current={selected() === pane && !app.query().view ? "page" : undefined} onClick={() => select(pane)}>
            <Icon name={icon} />{label}
          </button>}</For>
      </nav>
      <div class="nav-lists">
        <h3>Archives<Show when={!app.readonly}>
          <button aria-label="Manage archives, categories and views" class="square" onClick={() => {
            setDrawer(false); app.setManager(true);
          }}><Icon name={Plus} size={16} /></button>
        </Show></h3>
        <For each={app.state().archives} keyed={a => a.scope.archive}>{item => {
          const id = () => item().scope.archive;
          return <div>
            <button class={["nav-item", { chosen: app.query().archive === id() && !app.query().category }]}
              onClick={() => select("all", { archive: id() })}>
              <Icon name={Archive} /><span class="ellipsis">{item().name}</span>
              <Show when={item().kind === "shared"}><small>Shared</small></Show>
            </button>
            <For each={app.state().catalog.groups.filter(([archive]) => archive === id())}>{([, , category]) =>
              <button class={["nav-item", "indent", { chosen: app.query().category === category.id }]}
                onClick={() => select("all", { archive: id(), category: category.id })}>
                <svg width="12" height="12" aria-hidden="true"><circle cx="6" cy="6" r="4.5"
                  fill={category.accent === null ? "currentColor" : "#" + category.accent.toString(16).padStart(6, "0")} /></svg>
                <span class="ellipsis">{category.name}</span>
              </button>}</For>
          </div>;
        }}</For>
        <Show when={app.state().catalog.views.length}><h3>Saved views</h3>
          <For each={app.state().catalog.views}>{([archive, , view]) =>
            <button class={["nav-item", { chosen: app.query().view?.item === view.id }]}
              onClick={() => select("all", { view: { archive, item: view.id } })}>
              <Icon name={ListFilter} /><span class="ellipsis">{view.name}</span>
            </button>}</For>
        </Show>
      </div>
      <div class="nav-bottom">
        <button class={["nav-item", { chosen: selected() === "trash" }]} onClick={() => select("trash")}><Icon name={Trash2} />Trash</button>
        <button class={["nav-item", { chosen: selected() === "settings" }]} onClick={() => { setDrawer(false); void navigate("/settings"); }}>
          <Icon name={Settings2} />Settings
        </button>
        <div class="separator" />
        <button class="nav-item account" onClick={() => { setDrawer(false); void navigate("/settings"); }}>
          <span class="state-light" data-state={app.session()}></span><span class="ellipsis">{app.sync.summary() || (labels[app.session()] ?? "Local")}</span>
          <Icon name={ChevronRight} size={14} />
        </button>
      </div>
    </aside>
    <main id="content" tabindex={-1} inert={drawer()}>
      <div class="toolbar">
        <button class="square drawer-toggle" aria-label="Navigation" aria-controls="workspace-navigation"
          ref={el => { toggle = el; }} aria-expanded={drawer() ? "true" : "false"} onClick={() => menu(true)}><Icon name={Menu} /></button>
        <Show when={demo}><span class="tag" title="Example data resets on reload">Example<span class="tag-detail">· resets on reload</span></span></Show>
        <Show when={app.readonly}><span class="tag">Read-only export</span></Show>
        <Show when={!demo && !app.readonly}>
          <button type="button" class="sync-label ellipsis" title="Account and sync settings"
            onClick={() => void navigate("/settings")}>
            {app.sync.summary() || (app.page()?.pending ? app.page()?.pending + " queued" : labels[app.session()])}
          </button>
        </Show>
        <div class="push" />
        <Show when={selected() !== "settings"}>
          <button class="square" aria-label="Filter this view" title="Filter this view" onClick={() => find(false)}><Icon name={Search} /></button>
        </Show>
        <button aria-label="Lock Vault" title="Lock Vault on all tabs" class="square"
          onClick={() => app.lock("", true)}><Icon name={Lock} /></button>
        <Show when={!app.readonly}>
          <button class="primary" aria-label="Add task" onClick={() => void app.open()}>
            <Icon name={Plus} /><span>Add<span class="task-noun"> task</span></span>
          </button>
        </Show>
      </div>
      <Show when={searching()}><div class="searchbar">
        <input ref={el => { search = el; }} type="search" aria-label="Search tasks" value={input()}
          placeholder={app.query().pane === "search" ? "Search all archives" : "Filter this view"} maxlength={128} onInput={e => narrow(e.currentTarget.value)} />
        <select aria-label="Search fields" value={app.query().area ?? "summary"}
          onChange={event => {
            const area = event.currentTarget.value;
            if (area === "summary" || area === "notes" || area === "history") app.filter({ area });
          }}>
          <option value="summary">Titles, tags and categories</option>
          <option value="notes">Include bodies</option>
          <option value="history">Include bodies and history</option>
        </select>
        <button aria-label="Clear filter" class="square" onClick={() => { cancelSearch(); }}><Icon name={X} /></button>
      </div></Show>
      <Show when={!demo && !app.readonly && app.loaded() && !app.prefs().quiet}><Reminders /></Show>
      <Show when={app.saved() && !app.form() && !app.readonly}>
        <div class="notice">Unfinished draft
          <button onClick={() => app.setForm(app.saved())}>Resume</button>
          <button onClick={() => void app.saveDraft().catch(app.fail)}>Discard</button>
        </div>
      </Show>
      <Show when={app.page()?.conflicts}>
        <Reviews />
      </Show>
      {props.children}
    </main>
    <Show when={app.toast()} keyed>{item =>
      <div class="toast" inert={drawer()} role={item.failed ? "alert" : "status"}>
        {item.text}
        <Show when={item.undo} keyed>{undo => <button onClick={() => void app.mutate(undo, { text: "Undone" })}>Undo</button>}</Show>
        <button class="square" aria-label="Dismiss" onClick={app.dismiss}><Icon name={X} size={15} /></button>
      </div>
    }</Show>
  </div>;
}
