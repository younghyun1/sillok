import { createEffect, createSignal, For, Show } from "solid-js";
import type { Review } from "./messages.ts";
import { Dialog } from "./ui.tsx";
import { useWorkspace } from "./workspace.tsx";

export function Reviews() {
  const app = useWorkspace();
  const [opened, setOpened] = createSignal(false);
  const [entries, setEntries] = createSignal<Review[]>();
  const [before, setBefore] = createSignal<number | null>(null);
  function close() {
    setOpened(false);
    setEntries(undefined);
    setBefore(null);
  }

  createEffect(() => ({
    archive: app.query().archive, before: before(), showing: opened(), version: app.refresh(),
  }), ({ archive, before, showing }) => {
    if (!showing) return;
    let active = true;
    void app.client.request("conflicts", { archive, before }).then(changes => {
      if (active) setEntries(changes);
    }).catch(error => {
      if (active) { close(); app.fail(error); }
    });
    return () => { active = false; };
  });
  function keep(entry: Review) {
    void app.mutate(() => app.client.request("acknowledge", { archive: entry.archive, operation: entry.operation }),
      { text: "Marked as reviewed" });
  }

  return <div class="notice warning">
    <span>{app.page()?.conflicts} conflicting changes</span>
    <button onClick={() => setOpened(true)}>Review</button>
    <Show when={opened()}>
      <Dialog title="Changes to review" close={close}>
        <div class="stack audit">
          <p>Open the current task to make an edit. Marking a change as reviewed keeps its history and clears it on this device.</p>
          <Show when={entries()} fallback={<p role="status">Loading changes…</p>}>
            <ol>
              <For each={entries()} fallback={<li>No changes waiting on this page</li>}>{row =>
                <li>
                  <small>{row.name} · {row.mine ? "You" : "Another member"} · {new Date(row.at).toLocaleString()}</small>
                  <strong>{row.label}</strong>
                  <div class="proposal">{row.proposed}</div>
                  <Show when={row.title}><small>Current title · {row.title}</small></Show>
                  <div class="actions">
                    <Show when={row.item} keyed>{item =>
                      <button onClick={() => { close(); void app.open({ item, archive: row.archive }); }}>Open current task</button>
                    }</Show>
                    <Show when={!app.readonly}>
                      <button onClick={() => keep(row)}>Mark reviewed</button>
                    </Show>
                  </div>
                </li>
              }</For>
            </ol>
            <Show when={entries()?.length === 20}>
              <button onClick={() => setBefore(entries()?.at(-1)?.sequence ?? null)}>Earlier changes</button>
            </Show>
            <Show when={before() !== null}><button onClick={() => setBefore(null)}>Latest changes</button></Show>
          </Show>
        </div>
      </Dialog>
    </Show>
  </div>;
}
