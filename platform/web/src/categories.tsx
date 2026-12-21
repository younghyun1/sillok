import { createMemo, createSignal, For, onSettled, Show } from "solid-js";
import type { Group } from "./model.ts";
import { Pager } from "./pager.tsx";

/** The catalog is already in memory. Keep only six parent choices in the dialog at a time. */
export function ParentCategory(props: { choices: Group[]; current: Group | undefined }) {
  const [chosen, setChosen] = createSignal(props.current?.parent ?? "");
  const [open, setOpen] = createSignal(false);
  const [term, setTerm] = createSignal("");
  const [number, setNumber] = createSignal(1);
  const selected = () => props.choices.find(group => group.id === chosen())?.name ?? "Top level";
  const size = 6;
  const matches = createMemo(() => {
    const query = term().trim().normalize().toLowerCase();
    const blocked = new Set<string>();
    if (props.current) {
      const children = new Map<string, string[]>();
      for (const group of props.choices) {
        if (!group.parent) continue;
        const ids = children.get(group.parent);
        if (ids) ids.push(group.id);
        else children.set(group.parent, [group.id]);
      }
      blocked.add(props.current.id);
      for (const id of blocked) for (const child of children.get(id) ?? []) blocked.add(child);
    }
    return props.choices.filter(group => !blocked.has(group.id) && group.name.normalize().toLowerCase().includes(query));
  });
  const count = () => Math.ceil(matches().length / size);
  const page = () => Math.min(number(), Math.max(count(), 1));
  let input: HTMLInputElement | undefined;
  let trigger: HTMLButtonElement | undefined;
  function select(id: string) {
    setChosen(id);
    setOpen(false);
    setNumber(1);
    setTerm("");
    onSettled(() => trigger?.focus());
  }
  return <div class="parent-picker" onKeyDown={event => {
    if (open() && event.key === "Escape") { event.stopPropagation(); event.preventDefault(); select(chosen()); }
  }}>
    <input type="hidden" name="parent" value={chosen()} />
    <strong>Parent category</strong>
    <button type="button" class="outline parent-label" aria-label="Choose parent category"
      ref={el => { trigger = el; }} aria-expanded={open() ? "true" : "false"} onClick={() => {
        setOpen(!open());
        onSettled(() => input?.focus());
      }}><span>{selected()}</span></button>
    <Show when={open()}>
      <div class="parent-results">
        <input type="search" ref={el => { input = el; }} aria-label="Find parent category" placeholder="Find category"
          value={term()} maxlength={96} onInput={event => { setTerm(event.currentTarget.value); setNumber(1); }}
          onKeyDown={event => { if (event.key === "Enter") event.preventDefault(); }} />
        <button type="button" class="parent-label" onClick={() => select("")}>Top level</button>
        <For each={matches().slice((page() - 1) * size, page() * size)}>{group =>
          <button type="button" class="parent-label" onClick={() => select(group.id)}><span>{group.name}</span></button>
        }</For>
        <Show when={count() > 1}>
          <Pager name="Category pages" number={page()} pages={count()} next={page() < count()} previous={page() > 1}
            turn={action => setNumber(action === "first" ? 1 : page() + (action === "next" ? 1 : -1))} />
        </Show>
      </div>
    </Show>
  </div>;
}
