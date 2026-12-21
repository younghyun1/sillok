import { For, Show } from "solid-js";
import { ChevronLeft, ChevronRight, ChevronsLeft } from "lucide";
import { sizes, type Turn } from "./paging.ts";
import { Icon } from "./ui.tsx";
import { useWorkspace } from "./workspace.tsx";

type Props = {
  name: string; number: number; previous: boolean; next: boolean;
  turn: (action: Turn) => void;
  size?: number; keys?: boolean; pages?: number; busy?: boolean;
};

/** Never derive a total for a cursor query. Only a locally complete list knows its last page. */
export function Pager(props: Props) {
  return <nav class="pager" aria-label={props.name}>
    <Show when={props.size !== undefined}>
      <label class="page-size"><select aria-label="Items per page" value={props.size} disabled={props.busy}
        onChange={event => props.turn(Number(event.currentTarget.value))}>
        <For each={sizes}>{n => <option value={n}>{n}</option>}</For>
      </select><span>per page</span></label>
    </Show>
    <div class="page-buttons">
      <Show when={props.number > 2}><button type="button" class="square" aria-label="First page"
        disabled={props.busy} onClick={() => props.turn("first")}><Icon name={ChevronsLeft} size={16} /></button></Show>
      <button type="button" class="page-step" aria-label="Previous page" aria-keyshortcuts={props.keys ? "PageUp" : undefined}
        disabled={props.busy || !props.previous} onClick={() => props.turn("previous")}>
        <Icon name={ChevronLeft} size={16} /><span>Previous</span>
      </button>
      <span class="page-number" aria-live="polite" aria-atomic="true">Page {props.number}{props.pages ? " of " + props.pages : ""}</span>
      <button type="button" class="page-step" aria-label="Next page" aria-keyshortcuts={props.keys ? "PageDown" : undefined}
        disabled={props.busy || !props.next} onClick={() => props.turn("next")}>
        <span>Next</span><Icon name={ChevronRight} size={16} />
      </button>
    </div>
  </nav>;
}

export function ListPager() {
  const app = useWorkspace();
  return <Show when={app.page() && (app.query().pane !== "today" || app.query().after || app.page()?.next ||
    (app.page()?.items.length ?? 0) >= 16)}>
    <Pager keys name="List pages" number={app.trail().number} previous={app.trail().previous.length > 0}
      next={!!app.page()?.next} busy={app.busy() || app.selecting()} size={app.query().limit} turn={app.turn} />
  </Show>;
}
