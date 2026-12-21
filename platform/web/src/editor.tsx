import { createEffect, createMemo, createSignal, For, onSettled, Show } from "solid-js";
import { useNavigate } from "@solidjs/router";
import { Archive, Copy, Trash2 } from "lucide";
import type { Creation, Detail, Draft, Editor, Item, Status } from "./model.ts";
import { Dialog, explain, Icon } from "./ui.tsx";
import { ParentPicker } from "./parents.tsx";
import { DateField } from "./dates.tsx";
import { ScheduleFields } from "./schedule.tsx";
import { useWorkspace } from "./workspace.tsx";
import { History } from "./history.tsx";

type Action = "delete" | "restore" | "copy" | "close" | "stop" | "share" | "none";
const choices: Creation[] = ["Task", "Chore", "Log", "Objective"];

export default function Edit(props: { draft: Draft }) {
  const app = useWorkspace();
  const navigate = useNavigate();
  const [draft, setDraft] = createSignal<Draft>(props.draft);
  const [detail, setDetail] = createSignal<Detail>();
  const [error, setError] = createSignal("");
  const [confirm, setConfirm] = createSignal<Action>("none");
  const [review, setReview] = createSignal<{ overlap: boolean; changes: string[]; proposal: Draft }>();
  const [restore, setRestore] = createSignal(false);
  const [busy, setBusy] = createSignal(false);
  const form = () => draft().editor;
  const bodyLength = createMemo(() => Array.from(form().note).length);
  const archive = () => app.state().archives.find(item => item.scope.archive === form().key.archive);
  const shared = () => archive()?.kind === "shared";
  const existing = () => !!form().base;
  const write = () => !app.readonly && ["owner", "editor"].includes(archive()?.role ?? "");
  const trash = () => !!detail()?.reason;
  const controls = () => write() && !trash();
  const stale = () => existing() && detail() && (detail()?.version !== form().base ||
    detail()?.revision !== draft().schedule || detail()?.alert_version !== draft().reminder);
  const day = () => app.page()?.items.find(row => row.key.archive === form().key.archive && row.key.item === form().key.item);
  let timer: ReturnType<typeof setTimeout> | undefined;
  let closing = false;

  function update(value: Partial<Editor>): void {
    setReview(undefined);
    setDraft(old => ({ ...old, editor: { ...old.editor, ...value, dirty: true } }));
  }
  function item(value: Partial<Item>): void { update({ item: { ...form().item, ...value } }); }
  function create(kind: Creation): void {
    update({ creation: kind, item: { ...form().item, kind: kind === "Objective" ? "objective" : "task",
      status: kind === "Log" ? "completed" : existing() ? form().item.status : "open" } });
  }
  function trend(): void {
    const only = form().key;
    if (busy() || form().dirty) return;
    app.setForm(undefined);
    app.filter({ pane: "insights", archive: only.archive, only, text: "", view: null, parent: null, category: null });
    void navigate("/insights");
  }

  function close(): void {
    if (busy()) return;
    if (form().dirty && confirm() === "none") setConfirm("close");
    else if (confirm() !== "none") setConfirm("none");
    else app.setForm(undefined);
  }

  createEffect(() => draft(), value => {
    clearTimeout(timer);
    if (value.editor.dirty && controls()) timer = setTimeout(() => {
      if (!closing) void app.saveDraft(value).catch(reason => setError(explain(reason)));
    }, 500);
    return () => clearTimeout(timer);
  });
  createEffect(() => app.refresh(), () => {
    if (!existing()) return;
    let active = true;
    void app.client.request("detail", form().key).then(value => { if (active) { setDetail(value); setReview(undefined); } })
      .catch(reason => { if (active) setError(explain(reason)); });
    return () => { active = false; };
  });
  onSettled(() => () => { clearTimeout(timer); });

  async function finish(action: Action, keep?: boolean): Promise<void> {
    if (busy()) return;
    const edit = form();
    const base = edit.base;
    const key = edit.key;
    setError("");
    setBusy(true);
    clearTimeout(timer);
    closing = true;
    try {
      if (action === "close") {
        await app.saveDraft(keep ? draft() : undefined);
        app.setForm(undefined);
        return;
      }
      if (action === "delete" && base) {
        await app.client.change(key.archive, { type: "trash", item: key.item, base, reason: edit.reason.trim() });
        app.say({ text: "Moved to Trash" });
      } else if (action === "restore" && base) {
        await app.client.change(key.archive, { type: "restore", item: key.item, base, confirm_reminders: restore() });
        app.say({ text: "Restored" });
      } else {
        await app.client.call(action === "copy" ? "copy" : "commit", draft());
        app.say({ text: action === "copy" ? "Copied to Personal" : "Saved" });
      }
      if (app.saved()?.editor.key.item === key.item || edit.dirty)
        await app.saveDraft().catch(app.fail);
      app.setForm(undefined);
      app.reload();
    } catch (reason) {
      closing = false;
      setError(explain(reason));
      setBusy(false);
      setConfirm("none");
      if (edit.dirty) void app.saveDraft(draft()).catch(app.fail);
    }
  }

  async function compare(): Promise<void> {
    if (!stale() || busy()) return;
    setBusy(true);
    setError("");
    try {
      const next = await app.client.call("compare",draft());
      setReview(next);
    } catch (reason) { setError(explain(reason)); }
    finally { setBusy(false); }
  }

  function submit(): void {
    if (!controls() || stale() || confirm() !== "none" || bodyLength() > 2048) return;
    if (draft().schedule && form().creation !== "Chore") setConfirm("stop");
    else if (shared() && !existing()) setConfirm("share");
    else void finish("none");
  }

  return <Dialog title={existing() ? trash() ? "Trashed item" : "Details" : "Quick capture"} close={close}>
    <form class="edit" onSubmit={e => { e.preventDefault(); submit(); }}
      onKeyDown={e => { if (!e.isComposing && (e.ctrlKey || e.metaKey) && e.key === "Enter") { e.preventDefault(); e.currentTarget.requestSubmit(); } }}>
      <div class="edit-body">
        <fieldset disabled={busy() || !controls()} class="stack">
          <div class="segments" role="group" aria-label="Item type">
            <For each={choices.filter(value => !existing() || value !== "Log")}>{kind =>
              <button type="button" aria-pressed={form().creation === kind ? "true" : "false"} onClick={() => create(kind)}>
                {kind}
              </button>}</For>
          </div>
          <input class="title-input" data-initial type="text" required maxlength={4096} aria-label="Title"
            placeholder={form().creation === "Chore" ? "Stretch after breakfast" : "What needs doing?"}
            value={form().item.title} onInput={e => item({ title: e.currentTarget.value })} />
          <div class="task-body">
            <label>Body<textarea rows={4} aria-label="Body" placeholder="Add details, context or the next step"
              value={form().note} onInput={e => {
                const input = e.currentTarget;
                if (input.value.length > 4096 || input.value.includes("\0")) {
                  input.value = form().note;
                  setError("Body accepts up to 2,048 characters of plain text.");
                } else update({ note: input.value });
              }} /></label>
            <Show when={bodyLength() >= 1536}>
              <small role={bodyLength() > 2048 ? "alert" : "status"}>{bodyLength()} / 2,048 characters</small>
            </Show>
          </div>
          <Show when={!existing() && form().creation === "Chore"}>
            <small>Link one small action to something you already do.</small>
          </Show>
          <div class="fields">
            <label>Archive<select value={form().key.archive} disabled={existing()} onChange={e => update({
              key: { ...form().key, archive: e.currentTarget.value }, item: { ...form().item, categories: [] },
              parent: "", schedule: { ...form().schedule, follow: false, fields: { ...form().schedule.fields, Assignee: "anyone" } },
            })}>
              <For each={app.state().archives}>{entry =>
                <option value={entry.scope.archive} disabled={!["editor", "owner"].includes(entry.role)}>
                  {entry.name}{entry.kind === "shared" ? " · shared" : ""}
                </option>}</For>
            </select></label>
            <Show when={form().creation !== "Chore" || form().date}>
              <DateField label="Due date" value={form().date} change={date => update({ date })} />
            </Show>
          </div>
          <small class="hint"><Icon name={Archive} size={14}/>{shared() ? "Visible to everyone in this shared archive." : "Private to this account."}</small>
          <Show when={form().creation === "Chore"}>
            <ScheduleFields draft={draft()} shared={shared()} change={schedule => update({ schedule })} />
          </Show>
          <details open={existing() && form().creation !== "Chore"}>
            <summary>Parent, tags and details</summary>
            <div class="stack">
              <ParentPicker archive={form().key.archive} value={form().parent} exclude={[form().key.item]}
                exactTask={form().item.kind === "task"} change={parent => update({ parent })} />
              <label>Purpose<input value={form().purpose} maxlength={2048} onInput={e => update({ purpose: e.currentTarget.value })} /></label>
              <label>Tags<input placeholder="design, errands" value={form().tags} onInput={e => update({ tags: e.currentTarget.value })} /></label>
              <div class="fields">
                <label>Status<select value={form().item.status} onChange={e => item({ status: e.currentTarget.value as Status })}>
                  <For each={["open", "active", "blocked", "completed"]}>{status => <option value={status}>{status}</option>}</For>
                </select></label>
                <label>Icon<input value={form().item.icon} maxlength={16} onInput={e => item({ icon: e.currentTarget.value })} /></label>
                <label>Accent<input placeholder="#12665C" value={form().accent} maxlength={7} onInput={e => update({ accent: e.currentTarget.value })} /></label>
              </div>
            </div>
          </details>
          <div class="chips">
            <For each={app.state().catalog.groups.filter(([id]) => id === form().key.archive)}>{([, , group]) =>
              <button type="button" aria-pressed={form().item.categories.includes(group.id) ? "true" : "false"} onClick={() => {
                const list = form().item.categories;
                item({ categories: list.includes(group.id) ? list.filter(id => id !== group.id) : [...list, group.id] });
              }}>{group.name}</button>}</For>
          </div>
        </fieldset>
        <Show when={existing()}>
          <Show when={day()?.scheduled && !app.readonly && !trash()}>
            <button type="button" class="outline" onClick={() => void app.mutate(() =>
              app.client.request("mute", { key: form().key, muted: !day()?.muted }), { text: "Device preference updated" })}>
              {day()?.muted ? "Unmute on this device" : "Mute on this device"}
            </button>
          </Show>
          <Show when={detail()?.explanation.length}>
            <details><summary>Explain this reminder</summary>
              <For each={detail()?.explanation}>{line => <p>{line}</p>}</For>
              <small>The web app handles reminders in an open, unlocked tab.</small>
            </details>
          </Show>
          <History item={form().key} />
        </Show>
        <Show when={detail()?.reason}><p>Retraction reason · {detail()?.reason}</p></Show>
      </div>
      <Show when={stale()}><div class="notice warning" role="status">
        <strong>New version · {detail()?.item.title}</strong>
        <Show when={!trash() && controls()}>
          <button type="button" onClick={() => void compare()} disabled={busy()}>Compare changes</button>
          <Show when={review()}>{value => <div class="stack">
            <For each={value().changes}>{change => <span>{change}</span>}</For>
            <p>{value().overlap ? "Keep your fields where both edits overlap and include other updates." : "Combine the separate edits."} Review the result before saving.</p>
            <button type="button" disabled={busy()} onClick={() => { setDraft(value().proposal); setReview(undefined); }}>Apply to draft</button>
          </div>}</Show>
        </Show>
      </div></Show>
      <Show when={error()}><p role="alert">{error()}</p></Show>
      <Show when={confirm() === "none"} fallback={
        <div class="confirmation" role="group" aria-label="Confirmation">
          <Show when={confirm() === "delete"}>
            <p>Move this item to Trash and cancel future reminders? {detail()?.children ?? 0} children will remain.</p>
            <label>Reason<input value={form().reason} onInput={e => update({ reason: e.currentTarget.value })} /></label>
          </Show>
          <Show when={confirm() === "restore"}>
            <label class="check"><input type="checkbox" checked={restore()} onChange={e => setRestore(e.currentTarget.checked)} />Restart reminders</label>
          </Show>
          <Show when={confirm() === "copy"}><p>Create a new Personal item without its history, parent, categories or active alarms?</p></Show>
          <Show when={confirm() === "stop"}><p>End this schedule? Past check-ins will remain.</p></Show>
          <Show when={confirm() === "share"}><p>Everyone in {archive()?.name} can see the title, body and schedule. Save there?</p></Show>
          <Show when={confirm() === "close"}><p>Keep your changes as a private draft?</p></Show>
          <div class="actions"><button type="button" onClick={() => setConfirm("none")}>Cancel</button>
            <Show when={confirm() === "close"}><button type="button" class="danger" onClick={() => void finish("close", false)}>Discard</button></Show>
            <button class="primary" type="button" disabled={busy()} onClick={() => void finish(confirm(), true)}>
              {confirm() === "close" ? "Keep draft" : "Confirm"}
            </button>
          </div>
        </div>
      }>
        <div class="actions">
          <Show when={controls() && existing()}><button type="button" class="danger" onClick={() => setConfirm("delete")}><Icon name={Trash2}/>Trash</button></Show>
          <Show when={existing() && !form().dirty}><button type="button" onClick={trend}>Trend</button></Show>
          <Show when={!app.readonly && existing()}><button type="button" onClick={() => setConfirm("copy")}><Icon name={Copy}/>Copy</button></Show>
          <div class="push" />
          <Show when={trash() && write()}><button type="button" class="primary" onClick={() => setConfirm("restore")}>Restore</button></Show>
          <Show when={controls()}><button class="primary" disabled={busy() || !!stale() || bodyLength() > 2048 || !form().item.title.trim()}>Save</button></Show>
        </div>
      </Show>
    </form>
  </Dialog>;
}
