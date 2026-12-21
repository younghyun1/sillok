// Synthetic comparison only. This entry point is omitted from the personal storage distribution.
import init, { start } from "./wasm/canvas.js";
import { Client } from "./client.ts";
import { demo } from "./messages.ts";
import { initial, nowTime } from "./calendar.ts";
import type { Page, Ref } from "./model.ts";
import "./styles/canvas.css";

async function launch(): Promise<void> {
  if (!demo) throw new Error("Example only.");
  const client = new Client();
  const [{ state }] = await Promise.all([
    client.call("unlock", { password: "", recovery: "", previous: "", readonly: false }),
    init(),
  ]);
  let prior: Page | undefined;
  const query = initial();
  const bridge = async (operation: string, data: string, text: string): Promise<string> => {
    if (operation === "add") {
      const draft = await client.call("open", { archive: state.personal, item: null, creation: "Task",
        date: query.date, time: nowTime(), zone: query.zone });
      draft.editor.item.title = data;
      await client.call("commit", draft);
    } else if (operation === "check") {
      const key = JSON.parse(data) as Ref;
      const card = prior?.items.find(row => row.key.archive === key.archive && row.key.item === key.item);
      if (!card) throw new Error("Item changed.");
      const id = crypto.randomUUID();
      if (card.next) await client.request("act", { id, occasion: card.next,
        outcome: { type: "done", amount: card.amount }, supersedes: null });
      else await client.request("patch", { archive: key.archive,
        targets: [{ id, item: key.item, base: card.version }], action: { type: "status", value: "completed" } });
    }
    prior = await client.request("page", { ...query, text });
    return JSON.stringify(prior);
  };
  Object.defineProperty(window, "sillokCanvas", { value: bridge });
  window.addEventListener("pagehide", () => client.stop(), { once: true });
  start();
}

void launch().catch(() => { document.body.textContent = "The canvas comparison could not start."; });
