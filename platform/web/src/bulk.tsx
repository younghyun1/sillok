import { createSignal, For, Show } from "solid-js";
import { useWorkspace } from "./workspace.tsx";
import type { Patch } from "./model.ts";

export function Bulk(props: { clear: () => void }) {
  const app = useWorkspace();
  const [operation, setOperation] = createSignal("complete");
  const [value, setValue] = createSignal("");
  const archive = () => app.selected()[0]?.key.archive;
  const parents = () => app.page()?.items.filter(card => card.key.archive === archive() && card.objective) ?? [];
  function reset(): void { app.setSelected([]); props.clear(); }
  async function apply(): Promise<void> {
    const type = operation();
    let patch: Patch;
    switch (type) {
      case "attach": case "detach": if (!value()) return; patch = { type, value: value() }; break;
      case "move": case "due": patch = { type, value: value() || null }; break;
      default: patch = { type: "status", value: "completed" };
    }
    if (await app.patch(app.selected(), patch)) reset();
  }
  return <div class="bulk">
    <strong>{app.selected().length} selected</strong>
    <select aria-label="Bulk operation" value={operation()} onChange={e => { setOperation(e.currentTarget.value); setValue(""); }}>
      <option value="complete">Complete</option><option value="due">Set due date</option>
      <option value="attach">Add category</option><option value="detach">Remove category</option><option value="move">Set parent</option>
    </select>
    <Show when={operation() === "due"}>
      <input type="date" aria-label="New due date" value={value()} onInput={e => setValue(e.currentTarget.value)} />
    </Show>
    <Show when={operation() === "move"}>
      <select aria-label="New parent" value={value()} onChange={e => setValue(e.currentTarget.value)}>
        <option value="">No parent</option>
        <For each={parents()}>{card => <option value={card.key.item}>{card.title}</option>}</For>
      </select>
    </Show>
    <Show when={operation() === "attach" || operation() === "detach"}>
      <select aria-label="Category" value={value()} onChange={e => setValue(e.currentTarget.value)}>
        <option value="">Choose category</option>
        <For each={app.state().catalog.groups.filter(([id]) => id === archive())}>{([, , group]) =>
          <option value={group.id}>{group.name}</option>}</For>
      </select>
    </Show>
    <button class="primary" onClick={() => void apply()}>Apply</button>
    <button onClick={reset}>Cancel</button>
  </div>;
}
