import { For, Show } from "solid-js";
import { ChevronRight, FoldVertical, List, ListTree } from "lucide";
import type { Card, OutlineNode } from "./model.ts";
import { adjacent, changes, columns, entryId, supportsOutline } from "./hierarchy.ts";
import { useWorkspace } from "./workspace.tsx";
import { Pager } from "./pager.tsx";
import { Icon } from "./ui.tsx";

type Workspace = ReturnType<typeof useWorkspace>;

export function ListLayout() {
  const app = useWorkspace();
  const outline = () => !!app.query().outline;
  const blocked = () => app.busy() || app.selecting() || !app.loaded();
  const open = () => app.page()?.items.some(row => row.node?.page);
  function choose(flatList: boolean): void {
    if (blocked() || flatList !== outline()) return;
    const preference = app.query().pane === "today" ? "flatToday" : "flatList";
    app.appearance({ ...app.prefs(), [preference]: flatList });
    app.filter({}, flatList);
  }
  return <Show when={supportsOutline(app.query())}>
    <div class="task-layout">
      <button id="collapse-all" class="square" title="Collapse all branches" aria-label="Collapse all branches"
        disabled={blocked() || !outline() || !open()} onClick={() => app.disclose({ expanded: [] })}>
        <Icon name={FoldVertical} size={17} />
      </button>
      <div class="segments" role="group" aria-label="Task layout">
        <button disabled={blocked()} aria-pressed={outline() ? "true" : "false"} onClick={() => choose(false)}>
          <Icon name={ListTree} size={15} />Tree
        </button>
        <button disabled={blocked()} aria-pressed={outline() ? "false" : "true"} onClick={() => choose(true)}>
          <Icon name={List} size={15} />List
        </button>
      </div>
    </div>
  </Show>;
}

function show(app: Workspace, card: Card, number: number | null): void {
  const items = app.page()?.items;
  if (!items || app.selecting() || app.busy()) return;
  const outline = changes(items, card.key, number);
  if (!outline) { app.say({ text: "Collapse a branch before opening another." }); return; }
  app.disclose(outline, entryId(card.key));
}

/** Right enters a disclosed branch. Left folds a branch or focuses its nearest displayed parent. */
export function walk(app: Workspace, card: Card, right: boolean): void {
  const node = card.node;
  if (!node || app.busy() || app.selecting()) return;
  if (right && !node.page && node.children) show(app, card, 1);
  else if (!right && node.page) show(app, card, null);
  else {
    const key = adjacent(app.page()?.items ?? [], card, right);
    if (key) document.getElementById(entryId(key))?.focus();
  }
}

/** Use the full row height, including wrapped titles and the separate line of page controls. */
function Guides(props: { node: OutlineNode; pager?: boolean }) {
  return <span class="tree-guides" aria-hidden="true">
    <For each={columns(props.node, props.pager)}>{edge =>
      <span class="tree-column" data-edge={edge} />
    }</For>
  </span>;
}

/** One button owns the child count and expansion state, separate from editing and completion. */
export function Disclosure(props: { card: Card }) {
  const app = useWorkspace();
  const open = () => !!props.card.node?.page;
  const count = () => props.card.node?.children ?? 0;
  const label = () => (open() ? "Collapse " : "Expand ") + count() +
    (count() === 1 ? " subtask for " : " subtasks for ") + props.card.title;
  return <Show when={props.card.node}>{node =>
    <span class="tree-prefix">
      <Guides node={node()} />
      <span class="branch-gutter" data-open={open() ? "yes" : undefined} data-leaf={!count() && node().depth > 0 ? "yes" : undefined}>
        <Show when={count() > 0}>
          <button class="branch-toggle" id={"branch-" + entryId(props.card.key)}
            aria-label={label()} title={label()} aria-expanded={open() ? "true" : "false"}
            disabled={app.busy() || app.selecting()} onClick={() => show(app, props.card, open() ? null : 1)}>
            <Icon name={ChevronRight} size={16} />{count()}
          </button>
        </Show>
      </span>
    </span>
  }</Show>;
}

export function BranchPager(props: { card: Card }) {
  const app = useWorkspace();
  return <Show when={props.card.node}>{node =>
    <Show when={node().page}>{page =>
      <Show when={page().pages > 1}>
        <div class="branch-pages">
          <Guides node={node()} pager />
          <span class="branch-stem" aria-hidden="true" />
          <Pager caption="Subtasks" name={"Subtasks of " + props.card.title} number={page().number} pages={page().pages}
            jump={n => show(app, props.card, n)} busy={app.busy() || app.selecting()} />
        </div>
      </Show>
    }</Show>
  }</Show>;
}
