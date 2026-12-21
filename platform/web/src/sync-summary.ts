import { createEffect, createSignal, onSettled } from "solid-js";
import type { Client } from "./client.ts";
import type { Download } from "./messages.ts";
import type { Connections, State } from "./model.ts";

/** Read the worker's local summary on a sync event. Paging, typing and scrolling cause no request. */
export function service(client: Client, enabled: boolean, refresh: () => number, state: () => State, fail: (error: unknown) => void) {
  const [info, setInfo] = createSignal<Connections>();
  const [progress, setProgress] = createSignal<Download | null>(null);
  if (enabled) {
    createEffect(refresh, () => {
      let active = true;
      void client.request("connections", undefined).then(value => {
        if (active) setInfo(value);
      }).catch(error => { if (active) fail(error); });
      return () => { active = false; };
    });
    onSettled(() => {
      client.progress = setProgress;
      return () => { client.progress = () => {}; };
    });
  }
  const name = (archive: string) => state().archives.find(a => a.scope.archive === archive)?.name ?? "Archive";
  const paused = () => info()?.archives.filter(a => a.error) ?? [];
  const summary = () => {
    const data = progress();
    if (data) {
      const [archive, applied, through] = data;
      return name(archive) + " · " + applied.toLocaleString() + " / " + through.toLocaleString();
    }
    const stopped = paused()[0];
    if (stopped && info()?.signed_in) return "Sync paused · " + name(stopped.scope.archive);
    const count = info()?.signed_in ? info()?.invitations.length : 0;
    if (count) return count === 1 ? "1 invitation" : count + " invitations";
    return "";
  };
  return { info, summary, progress, paused, name };
}
