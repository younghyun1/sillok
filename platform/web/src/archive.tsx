import { createSignal, For, Show } from "solid-js";
import type { Change, Filter, Group } from "./model.ts";
import { Dialog, explain } from "./ui.tsx";
import { useWorkspace } from "./workspace.tsx";
import { Criteria } from "./criteria.tsx";

const modes = ["Archive", "Category", "Saved view"] as const;
type Mode = typeof modes[number];
const fresh = (): Filter => ({
  id: crypto.randomUUID(), name: "", all: [], any: [], exclude: [], position: 0, group: "none", compact: false,
});

export default function Manage() {
  const app = useWorkspace();
  const [archive, setArchive] = createSignal(app.query().archive ?? app.state().personal);
  const [mode, setMode] = createSignal<Mode>("Archive");
  const [name, setName] = createSignal("");
  const [shared, setShared] = createSignal(false);
  const [error, setError] = createSignal("");
  const [saving, setSaving] = createSignal(false);
  const [group, setGroup] = createSignal<Group>();
  const [view, setView] = createSignal(fresh());
  const [base, setBase] = createSignal<string | null>(null);
  const [confirm, setConfirm] = createSignal(false);
  const groups = () => app.state().catalog.groups.filter(([id]) => id === archive());
  const views = () => app.state().catalog.views.filter(([id]) => id === archive());
  const target = () => app.state().archives.find(a => a.scope.archive === archive());
  const close = () => app.setManager(false);

  function reset(): void {
    setBase(null);
    setGroup(undefined);
    setView(fresh());
    setName("");
    setError("");
    setConfirm(false);
  }

  function load(id: string): void {
    reset();
    if (mode() === "Category") {
      const g = groups().find(([, , group]) => group.id === id);
      if (g) { setGroup(g[2]); setBase(g[1]); setName(g[2].name); }
    } else {
      const v = views().find(([, , view]) => view.id === id);
      if (v) { setView(v[2]); setBase(v[1]); setName(v[2].name); }
    }
  }

  async function save(form: HTMLFormElement): Promise<void> {
    if (saving()) return;
    const data = new FormData(form);
    setSaving(true);
    setError("");
    try {
      if (mode() === "Archive") {
        await app.client.request("archive", { name: name().trim(), shared: shared() });
      } else {
        const changes: Change[] = [];
        const old = base();
        if (mode() === "Category") {
          const id = group()?.id ?? crypto.randomUUID();
          const category: Group = { id, name: name().trim(), icon: String(data.get("icon") ?? ""),
            parent: String(data.get("parent") ?? "") || null,
            accent: Number.parseInt(String(data.get("accent")).slice(1), 16), position: Number(data.get("position")) };
          if (confirm() && old) changes.push({ type: "ungroup", base: old, category: id });
          else changes.push({ type: "group", base: old, category });
        } else {
          if (confirm() && old) changes.push({ type: "forget", base: old, view: view().id });
          else changes.push({ type: "filter", base: old, view: { ...view(), name: name().trim(), position: Number(data.get("position")) } });
        }
        await app.client.request("save", { archive: archive(),
          mutations: changes.map(change => ({ id: crypto.randomUUID(), change })) });
      }
      if (confirm()) app.filter({ category: null, view: null });
      app.reload();
      app.say({ text: confirm() ? "Removed" : "Saved" });
      close();
    } catch (reason) {
      setError(explain(reason));
      setConfirm(false);
    } finally { setSaving(false); }
  }

  return <Dialog title="Organize" close={close}>
    <form class="edit" onSubmit={e => { e.preventDefault(); void save(e.currentTarget); }}>
      <div class="edit-body stack">
        <div class="segments"><For each={modes}>{entry =>
          <button type="button" aria-pressed={mode() === entry ? "true" : "false"} onClick={() => { reset(); setMode(entry); }}>{entry}</button>
        }</For></div>
        <Show when={mode() !== "Archive"}>
          <div class="fields">
            <label>Store in<select value={archive()} onChange={e => { setArchive(e.currentTarget.value); reset(); }}>
              <For each={app.state().archives.filter(a => ["owner", "editor"].includes(a.role))}>{a =>
                <option value={a.scope.archive}>{a.name}</option>}</For>
            </select></label>
            <label>Edit or create<select value={base() ? group()?.id ?? view().id : ""} onChange={e => load(e.currentTarget.value)}>
              <option value="">Create new</option>
              <For each={mode() === "Category" ? groups().map(row => row[2]) : views().map(row => row[2])}>
                {entry => <option value={entry.id}>{entry.name}</option>}</For>
            </select></label>
          </div>
          <Show when={target()?.kind === "shared"}><p>These changes will be visible to everyone in {target()?.name}.</p></Show>
        </Show>
        <label>Name<input data-initial required maxlength={96} value={name()} onInput={e => setName(e.currentTarget.value)} /></label>
        <Show when={mode() === "Archive"}>
          <label class="check"><input type="checkbox" checked={shared()} onChange={e => setShared(e.currentTarget.checked)}/>Shared list</label>
          <small>Only this device can read a new archive until you publish it and grant access.</small>
        </Show>
        <Show when={mode() === "Category"}>
          <div class="fields">
            <label>Parent<select name="parent" value={group()?.parent ?? ""}><option value="">Top level</option>
              <For each={groups().filter(([, , g]) => g.id !== group()?.id)}>{([, , g]) =>
                <option value={g.id}>{g.name}</option>}</For>
            </select></label>
            <label>Icon<input name="icon" maxlength={16} value={group()?.icon ?? ""} /></label>
            <label>Accent<input name="accent" type="color" value={"#" + (group()?.accent ?? 0x12665c).toString(16).padStart(6, "0")} /></label>
          </div>
        </Show>
        <Show when={mode() === "Saved view"}>
          <Criteria view={view()} archive={archive()} change={setView} />
        </Show>
        <Show when={mode() !== "Archive"}>
          <label>Sort order<input name="position" type="number" value={group()?.position ?? view().position} /></label>
        </Show>
      </div>
      <Show when={error()}><p role="alert">{error()}</p></Show>
      <Show when={confirm()}><p role="alert">Remove {name()}? Tasks remain in their original archive.{mode() === "Category" ? " Child categories move up one level. Views using this category will need repair." : ""}</p></Show>
      <div class="actions">
        <Show when={base()}><button type="button" class="danger" onClick={() => setConfirm(!confirm())}>{confirm() ? "Cancel" : "Remove"}</button></Show>
        <button class="primary" disabled={saving() || !name().trim()}>{confirm() ? "Confirm removal" : "Save"}</button>
      </div>
    </form>
  </Dialog>;
}
