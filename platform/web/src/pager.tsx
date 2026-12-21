import { createSignal, For, onSettled, Show } from "solid-js";
import { ChevronLeft, ChevronRight, ChevronsLeft, ChevronsRight } from "lucide";
import { pageWindow, sizes } from "./paging.ts";
import { Icon } from "./ui.tsx";
import { useWorkspace } from "./workspace.tsx";

type Props = {
  name: string; caption?: string; number: number; pages: number;
  jump: (number: number) => void;
  size?: number; keys?: boolean; busy?: boolean;
  resize?: (limit: number) => void;
};

/** The width of the navigation cluster is independent of the active page and loading state. */
export function Pager(props: Props) {
  let rail: HTMLElement | undefined;
  const [slots, setSlots] = createSignal(3);
  const [draft, setDraft] = createSignal<string>();
  const jump = (target: number) => {
    if (!props.busy && target !== props.number) props.jump(target);
  };
  const cells = () => pageWindow(props.number, props.pages, slots());
  const go = () => {
    const value = draft();
    setDraft(undefined);
    if (props.busy || value === undefined || !/^\d+$/.test(value)) return;
    const number = Math.min(props.pages, Math.max(1, Number(value)));
    jump(number);
  };
  onSettled(() => {
    if (!rail) return;
    const observer = new ResizeObserver(([entry]) => {
      const rem = parseFloat(getComputedStyle(document.documentElement).fontSize);
      const width = (entry?.contentRect.width ?? 0) / rem;
      setSlots(width >= 46 ? 7 : width >= 35 ? 5 : width >= 16 ? 3 : 1);
    });
    observer.observe(rail);
    return () => observer.disconnect();
  });

  return <nav ref={node => { rail = node; }} class="pager numbered"
    aria-label={props.name} aria-busy={props.busy ? "true" : "false"}>
    <Show when={props.caption}><span class="branch-label">{props.caption}</span></Show>
    <Show when={props.size !== undefined}>
      <label class="page-size"><select aria-label="Items per page" value={props.size} disabled={props.busy}
        onChange={event => props.resize?.(Number(event.currentTarget.value))}>
        <For each={sizes}>{n => <option value={n}>{n}</option>}</For>
      </select><span>per page</span></label>
    </Show>
    <div class="page-buttons">
      <button type="button" class="page-step" aria-label="First page" title="First page"
        disabled={props.busy || props.number === 1} onClick={() => jump(1)}><Icon name={ChevronsLeft} size={16} /></button>
      <button type="button" class="page-step" aria-label="Previous page" title="Previous page" aria-keyshortcuts={props.keys ? "PageUp" : undefined}
        disabled={props.busy || props.number === 1} onClick={() => jump(props.number - 1)}><Icon name={ChevronLeft} size={16} /></button>
      <span class="page-number" aria-live="polite" aria-atomic="true">Page {props.number} of {props.pages}</span>
        <For each={cells()} keyed={n => n}>{value =>
          <button type="button" class="page-link" aria-label={"Page " + value()}
            aria-current={props.number === value() ? "page" : undefined} disabled={props.busy}
            onClick={() => jump(value())}>{value()}</button>
        }</For>
      <button type="button" class="page-step" aria-label="Next page" title="Next page" aria-keyshortcuts={props.keys ? "PageDown" : undefined}
        disabled={props.busy || props.number === props.pages} onClick={() => jump(props.number + 1)}><Icon name={ChevronRight} size={16} /></button>
        <button type="button" class="page-step" aria-label="Last page" title="Last page"
          disabled={props.busy || props.number === props.pages} onClick={() => jump(props.pages)}><Icon name={ChevronsRight} size={16} /></button>
    </div>
      <label class="page-jump">
        <input type="text" inputmode="numeric" maxlength={10} aria-label="Go to page" title="Type a page number and press Enter"
          autocomplete="off" value={draft() ?? String(props.number)} disabled={props.pages < 2}
          onFocus={e => e.currentTarget.select()} onInput={e => setDraft(e.currentTarget.value)}
          onBlur={() => setDraft(undefined)} onKeyDown={event => {
            if (event.key === "Enter" || event.key === "Escape") {
              event.preventDefault();
              event.stopPropagation();
              if (event.key === "Enter") go();
              else { setDraft(undefined); event.currentTarget.blur(); }
            }
          }} />
        <span>of {props.pages}</span>
      </label>
  </nav>;
}

export function ListPager() {
  const app = useWorkspace();
  const position = () => app.page()?.pagination;
  return <Show when={position()}>{p =>
    <Pager keys name="List pages" number={p().number} pages={p().pages} jump={app.jump}
      busy={app.busy() || app.selecting()} size={app.query().limit} resize={app.turn} />
  }</Show>;
}
