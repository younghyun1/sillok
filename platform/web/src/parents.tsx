import { createEffect, createMemo, createSignal, For, onSettled, Show } from "solid-js";
import { Check, Search, X } from "lucide";
import type { Parents } from "./model.ts";
import { Pager } from "./pager.tsx";
import { explain, Icon } from "./ui.tsx";
import { useWorkspace } from "./workspace.tsx";

type Props = {
  archive: string; value: string; exclude: string[]; exactTask?: boolean;
  change: (item: string) => void;
};

const empty: Parents = { selected: null, items: [], next: null };

/** Search only the active archive. A closed picker resolves an existing label without exposing choices. */
export function ParentPicker(props: Props) {
  const app = useWorkspace();
  const [open, setOpen] = createSignal(false);
  const [text, setText] = createSignal("");
  const [completed, setCompleted] = createSignal(false);
  const [number, setNumber] = createSignal(1);
  const [page, setPage] = createSignal(empty);
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal("");
  const archive = createMemo(() => props.archive);
  const chosen = createMemo(() => props.value || null);
  const task = createMemo(() => !!props.exactTask);
  const exclusion = createMemo(() => props.exclude.join(","));
  const selection = () => page().selected?.id === chosen() ? page().selected : null;
  let trigger: HTMLButtonElement | undefined;
  let input: HTMLInputElement | undefined;
  let list: HTMLDivElement | undefined;
  let enter: string | undefined;

  function reset(): void {
    setNumber(1);
  }

  function pick(row: Parents["items"][number]): void {
    setPage({ ...empty, selected: row });
    props.change(row.id);
    close();
  }

  function close(): void {
    enter = undefined;
    setOpen(false);
    setText("");
    reset();
    onSettled(() => trigger?.focus());
  }

  function jump(target: number): void {
    if (!busy()) setNumber(target);
  }

  createEffect(() => [archive(), exclusion(), task()] as const, () => { enter = undefined; reset(); setPage(empty); });
  createEffect(() => ({
    archive: archive(), chosen: chosen(), exclude: exclusion(), text: text(), completed: completed(), exact_task: task(),
    after: null, number: number(), visible: open(), generation: app.state().generation,
  }), ({ visible, generation: _generation, ...request }) => {
    setError("");
    if (!request.archive || (!visible && !request.chosen)) {
      setPage(empty);
      setBusy(false);
      return;
    }
    let active = true;
    setBusy(true);
    const timer = setTimeout(() => {
      const exclude = request.exclude ? request.exclude.split(",") : [];
      void app.client.request("parents", { ...request, exclude }).then(result => {
        if (active) {
          // Enter can arrive inside the debounce interval. Never accept a previous search's first row.
          const first = result.items[0];
          if (first && visible && enter === request.text && input === document.activeElement && input.value === enter) {
            pick(first);
            return;
          }
          enter = undefined;
          setPage(result);
          if (result.pagination) setNumber(result.pagination.number);
        }
      }).catch(reason => {
        if (active) { enter = undefined; setError(explain(reason)); setPage(empty); }
      }).finally(() => { if (active) setBusy(false); });
    }, request.text && request.number === 1 ? 120 : 0);
    return () => { active = false; clearTimeout(timer); };
  });

  function keys(event: KeyboardEvent): void {
    if (!open() || event.isComposing) return;
    if (event.key === "Escape") {
      event.stopPropagation();
      event.preventDefault();
      close();
      return;
    }
    const rows = Array.from(list?.querySelectorAll<HTMLButtonElement>("button") ?? []);
    const index = rows.findIndex(row => row === event.target);
    if (event.target !== input && index < 0) return;
    if (event.key === "Enter" && event.target === input) {
      event.preventDefault();
      event.stopPropagation();
      if (event.repeat || !input) return;
      if (busy()) enter = input.value;
      else rows[0]?.click();
    } else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      (event.key === "ArrowDown" ? rows[index + 1] : rows[index - 1] ?? input)?.focus();
    }
  }

  return <div class="parent-picker" role="group" aria-label="Parent" onKeyDown={keys}>
    <strong>Parent</strong>
    <div class="parent-line">
      <button type="button" class="outline parent-label" aria-label="Choose parent" aria-expanded={open() ? "true" : "false"}
        ref={el => { trigger = el; }} onClick={() => {
          if (open()) close();
          else { setOpen(true); onSettled(() => input?.focus()); }
        }}>
        <span title={selection()?.title}>{selection()?.title ?? (chosen() ? busy() ? "Looking up parent…" : chosen() : "No parent")}</span>
        <Icon name={open() ? X : Search} size={16} />
      </button>
      <Show when={chosen()}><button type="button" class="quiet" onClick={() => { props.change(""); close(); }}>Clear</button></Show>
    </div>
    <Show when={open()}>
      <div class="parent-results">
        <input type="search" aria-label="Find a parent" placeholder={task() ? "Objective title or item ID" : "Objective title or ID"}
          ref={el => { input = el; }} value={text()} maxlength={128} onBlur={() => { enter = undefined; }}
          onInput={event => {
            enter = undefined;
            const value = event.currentTarget.value;
            if (value !== text()) { setBusy(true); setText(value); reset(); }
          }} />
        <label class="check"><input type="checkbox" checked={completed()} onChange={event => {
          setCompleted(event.currentTarget.checked); reset();
        }} />Include completed</label>
        <Show when={(page().pagination?.pages ?? 1) > 1 && page().pagination}>{p =>
          <Pager name="Parent pages" number={p().number} pages={p().pages} busy={busy()} jump={jump} />
        }</Show>
          <div class="parent-matches" aria-busy={busy() ? "true" : "false"} ref={el => { list = el; }}>
            <For each={page().items}>{row =>
              <button type="button" class="parent-label" disabled={busy()} aria-pressed={chosen() === row.id ? "true" : "false"}
                onClick={() => pick(row)}>
                <span title={row.title}>{row.title}</span>
                <Show when={row.completed}><small>Done</small></Show>
                <Show when={row.id === chosen()}><Icon name={Check} size={15} /></Show>
              </button>
            }</For>
          </div>
        <Show when={!page().items.length && !error()}><small role="status">{busy() ? "Searching…" : "No matching objectives in this archive."}</small></Show>
      </div>
    </Show>
    <Show when={error()}><small role="alert">{error()}</small></Show>
  </div>;
}
