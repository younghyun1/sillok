import { Show } from "solid-js";
import { useNavigate } from "@solidjs/router";
import { CalendarClock, Check, CornerDownRight, Repeat2 } from "lucide";
import { displayClock, displayDay, today } from "./calendar.ts";
import type { Card } from "./model.ts";
import { useWorkspace } from "./workspace.tsx";
import { Icon } from "./ui.tsx";
import { BranchPager, Disclosure, walk } from "./outline.tsx";
import { entryId } from "./hierarchy.ts";

export const identity = (item: Card) => item.key.archive + "/" + item.key.item;

export function TaskRow(props: { card: Card; archive: string; settle: (next: () => void) => void; select: (card: Card, range: boolean) => void }) {
  const app = useWorkspace();
  const navigate = useNavigate();
  const row = () => props.card;
  const selected = () => app.selected().some(card => identity(card) === identity(row()));
  const canEdit = () => !app.readonly && row().editable && !row().trashed;
  const sameArchive = () => !app.selected().length || app.selected()[0]?.key.archive === row().key.archive;
  const canAct = () => !app.readonly && !row().trashed && (row().scheduled ? !!row().next?.eligible : row().editable);
  const checked = () => row().scheduled ? !row().next && row().summary.done + row().early > 0 : row().completed;
  const description = () => row().scheduled ? checked() ? "Checked in" : "Check in" : checked() ? "Reopen" : "Complete";
  let container: HTMLLIElement | undefined;

  function toggle(): void {
    const card = row();
    if (!canAct() || app.selecting() || app.busy()) return;
    const before = app.page();
    const query = app.query();
    const source = container;
    const buttons = Array.from(document.querySelectorAll<HTMLButtonElement>(".row-open"));
    const index = buttons.findIndex(button => container?.contains(button));
    const target = (buttons[index + 1] ?? buttons[index - 1])?.id;
    function advance(): void {
      const active = document.activeElement;
      if (app.query() !== query || app.selecting() || document.querySelector("dialog[open]") ||
        (active !== document.body && !source?.contains(active))) return;
      const next = target ? document.getElementById(target) : null;
      (next ?? document.querySelector<HTMLElement>(".finished summary, .add-row"))?.focus();
    }
    const saving = card.scheduled && card.next ? app.act(card.next, { type: "done", amount: card.amount })
      : app.patch([card], { type: "status", value: card.completed ? "open" : "completed" });
    void saving.then(saved => {
      if (!saved) return;
      if (before !== app.page()) advance();
      else props.settle(advance);
    });
  }

  function move(event: KeyboardEvent): void {
    if (event.isComposing || event.metaKey || event.ctrlKey || event.altKey) return;
    if (row().node && (event.key === "ArrowLeft" || event.key === "ArrowRight")) {
      event.preventDefault();
      if (!event.repeat) walk(app, row(), event.key === "ArrowRight");
      return;
    }
    if (event.key === "Enter" && event.repeat) { event.preventDefault(); return; }
    if (event.key === " ") {
      event.preventDefault();
      if (event.repeat) return;
      if (app.selecting() || event.shiftKey) {
        if (canEdit()) props.select(row(), event.shiftKey);
      } else toggle();
      return;
    }
    if (event.key !== "ArrowUp" && event.key !== "ArrowDown") return;
    event.preventDefault();
    const buttons = Array.from(document.querySelectorAll<HTMLButtonElement>(".row-open"));
    const index = buttons.findIndex(button => container?.contains(button));
    buttons[index + (event.key === "ArrowUp" ? -1 : 1)]?.focus();
  }

  return <li class={["task", { selected: selected(), completed: checked() }]} ref={el => { container = el; }}
    data-depth={row().node ? Math.min(6, row().node?.depth ?? 0) : undefined}
    aria-level={row().node ? (row().node?.depth ?? 0) + 1 : undefined}>
    <Disclosure card={row()} />
    <Show when={app.selecting()} fallback={
      <button class="tick" aria-label={description() + " " + row().title} disabled={!canAct()} onClick={toggle}>
        <span><Show when={checked()}><Icon name={Check} size={14} /></Show></span>
      </button>}>
      <input type="checkbox" checked={selected()} disabled={!canEdit() || !sameArchive()} aria-label={"Select " + row().title}
        onClick={e => props.select(row(), e.shiftKey)} />
    </Show>
    <button class="row-open" id={entryId(row().key)} title={row().title} onKeyDown={move}
      onClick={e => (app.selecting() || e.shiftKey) && canEdit() ? props.select(row(), e.shiftKey) : void app.open(row().key)}>
      <span class="task-label">
        <span class="title-line">
          <Show when={row().icon}><span class="glyph">{row().icon}</span></Show>
          <span class="ellipsis">{row().title}</span>
        </span>
        <Show when={row().parent_title}>{name =>
          <span class="parent-context" title={"Parent: " + name()}>
            <Icon name={CornerDownRight} size={12} /><span class="ellipsis">{name()}</span>
          </span>
        }</Show>
      </span>
      <span class="task-context">
        <Show when={row().status !== "open"}><span>{row().status}</span></Show>
        <span>{props.archive}</span>
        <Show when={row().next} fallback={
          <Show when={row().due} keyed>{date => <span class={{ overdue: date < today() && !row().completed }}>{displayDay(date)}</span>}</Show>
        }>{slot => <span class="time">{slot().outcome?.type === "snooze" ?
          displayClock((slot().outcome as { until: string }).until) : displayClock(slot().slot.when)}</span>}</Show>
      </span>
    </button>
    <Show when={!app.selecting() && row().recurring && !row().trashed}>
      <button class="square" title="Chore check-ins" aria-label={"Chore check-ins for " + row().title} onClick={() => {
        app.filter({ pane: "insights", only: row().key });
        void navigate("/insights");
      }}><Icon name={Repeat2} size={16} /></button>
    </Show>
    <Show when={canAct() && !app.selecting() && row().next}>{slot =>
      <button title="Snooze…" aria-label={"Snooze " + row().title} class="square snooze"
        onClick={() => app.setSnooze(slot())}>
        <Icon name={CalendarClock} size={16} />
      </button>
    }</Show>
    <BranchPager card={row()} />
  </li>;
}
