import { createSignal, For, Match, Show, Switch } from "solid-js";
import { X } from "lucide";
import { useWorkspace } from "./workspace.tsx";
import type { Filter, Predicate, Status } from "./model.ts";
import { Icon } from "./ui.tsx";

const groups = { all: "All of", any: "Any of", exclude: "Exclude" } as const;
const fields = ["recurring", "frequency", "category", "status", "tag", "archive", "kind", "repository", "parent", "due"] as const;
type Kind = typeof fields[number];

export function Criteria(props: { view: Filter; archive: string; change: (value: Filter) => void }) {
  const app = useWorkspace();
  const [type, setType] = createSignal<Kind>("recurring");
  const [text, setText] = createSignal("");
  const [through, setThrough] = createSignal("");
  const [group, setGroup] = createSignal<keyof typeof groups>("all");
  const categories = () => app.state().catalog.groups.filter(([id]) => id === props.archive);
  const archives = () => app.state().archives.filter(a => props.archive === app.state().personal || a.scope.archive === props.archive);

  function predicate(): Predicate {
    const key = type();
    const value = text().trim();
    switch (key) {
      case "recurring": return "recurring";
      case "due": return { due: { from: value, through: through() } };
      case "status": return { status: value as Status };
      case "kind": return { kind: value === "task" ? "task" : "objective" };
      case "archive": return { archive: value };
      case "frequency": return { frequency: value };
      case "parent": return { parent: value };
      case "repository": return { repository: value };
      case "category": return { category: value };
      case "tag": return { tag: value };
    }
  }
  function label(value: Predicate): string {
    if (value === "recurring") return "Recurring";
    if ("due" in value) return value.due.from + " to " + value.due.through;
    if ("category" in value) return categories().find(([, , g]) => g.id === value.category)?.[2].name ?? "Missing category";
    if ("archive" in value) return archives().find(a => a.scope.archive === value.archive)?.name ?? "Missing archive";
    return Object.keys(value)[0] + " · " + String(Object.values(value)[0]);
  }

  return <div class="stack">
    <div class="fields">
      <label>Match<select value={group()} onChange={e => setGroup(e.currentTarget.value as keyof typeof groups)}>
        <For each={Object.entries(groups)}>{([key, name]) => <option value={key}>{name}</option>}</For>
      </select></label>
      <label>Field<select value={type()} onChange={e => { setText(""); setType(e.currentTarget.value as Kind); }}>
        <For each={fields}>{key => <option value={key}>{key}</option>}</For>
      </select></label>
      <Switch fallback={<label>Value<input value={text()} onInput={e => setText(e.currentTarget.value)} /></label>}>
        <Match when={type() === "recurring"}><small>Include repeating schedules.</small></Match>
        <Match when={type() === "due"}>
          <label>From<input type="date" value={text()} onChange={e => setText(e.currentTarget.value)} /></label>
          <label>Through<input type="date" value={through()} onChange={e => setThrough(e.currentTarget.value)} /></label>
        </Match>
        <Match when={["category", "archive", "frequency", "kind", "status"].includes(type())}>
          <label>Value<select value={text()} onChange={e => setText(e.currentTarget.value)}>
            <option value="">Choose</option>
            <Show when={type() === "archive"}><For each={archives()}>{a => <option value={a.scope.archive}>{a.name}</option>}</For></Show>
            <Show when={type() === "category"}><For each={categories()}>{([, , g]) => <option value={g.id}>{g.name}</option>}</For></Show>
            <For each={type() === "frequency" ? ["once", "elapsed", "hourly", "daily", "weekly", "monthly", "yearly", "after", "goal"]
              : type() === "status" ? ["open", "active", "blocked", "completed"] : type() === "kind" ? ["task", "objective"] : []}>
              {value => <option value={value}>{value}</option>}</For>
          </select></label>
        </Match>
      </Switch>
      <button type="button" class="outline" disabled={type() !== "recurring" && !text().trim() || type() === "due" && !through()}
        onClick={() => props.change({ ...props.view, [group()]: [...props.view[group()], predicate()] })}>Add condition</button>
    </div>
    <For each={Object.keys(groups) as (keyof typeof groups)[]}>{key =>
      <div class="chips">
        <For each={props.view[key]}>{(item, i) =>
          <button type="button" onClick={() => props.change({ ...props.view, [key]: props.view[key].filter((_, index) => index !== i()) })}>
            {groups[key]} · {label(item)}<Icon name={X} size={12}/>
          </button>}</For>
      </div>}</For>
    <div class="fields">
      <label>Group by<select value={props.view.group} onChange={e => props.change({ ...props.view, group: e.currentTarget.value as Filter["group"] })}>
        <For each={["none", "archive", "day", "status", "parent"]}>{group => <option value={group}>{group}</option>}</For>
      </select></label>
      <label class="check"><input type="checkbox" checked={props.view.compact}
        onChange={e => props.change({ ...props.view, compact: e.currentTarget.checked })}/>Compact rows</label>
    </div>
  </div>;
}
