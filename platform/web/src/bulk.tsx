import { createSignal, For, Show } from "solid-js";
import { DateField } from "./dates.tsx";
import { ParentPicker } from "./parents.tsx";
import { useWorkspace } from "./workspace.tsx";
import type { Patch } from "./model.ts";

export function Bulk() {
  const app = useWorkspace();
  const [operation, setOperation] = createSignal("complete");
  const [value, setValue] = createSignal("");
  const archive = () => app.selected()[0]?.key.archive;
  function reset(): void { app.choose(false); }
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
      <DateField label="New due date" value={value()} change={date => setValue(date)} />
    </Show>
    <Show when={operation() === "move"}>
      <ParentPicker archive={archive() ?? ""} value={value()} exclude={app.selected().map(row => row.key.item)} change={id => setValue(id)} />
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
