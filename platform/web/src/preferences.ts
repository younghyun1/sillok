import { createSignal } from "solid-js";
import type { Client } from "./client.ts";
import type { Ref } from "./model.ts";

type Theme = "system" | "dark" | "light" | "contrast";
type Preferences = { theme: Theme; compact: boolean; reduce: boolean; quiet: boolean; flatList: boolean; flatToday: boolean };
const defaults: Preferences = { theme: "system", compact: false, reduce: false, quiet: false, flatList: false, flatToday: false };

/** Persist layout alongside this vault's other display settings. Open branches stay in the viewport. */
export function preferences(client: Client, key: () => Ref, readonly: boolean, fail: (error: unknown) => void) {
  const [loaded, setLoaded] = createSignal(false);
  const [prefs, setPrefs] = createSignal<Preferences>(defaults);
  function appearance(next: Preferences): void {
    setPrefs(next);
    if (!readonly) void client.request("draft", { key: key(), content: JSON.stringify(next) }).catch(fail);
  }
  async function loadPreferences(): Promise<void> {
    try {
      const draft = await client.request("resume", key());
      if (draft) setPrefs({ ...defaults, ...JSON.parse(draft.content) as Preferences });
    } catch (error) { fail(error); }
    finally { setLoaded(true); }
  }
  return { loaded, prefs, appearance, loadPreferences };
}
