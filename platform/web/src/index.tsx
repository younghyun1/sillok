import { render } from "@solidjs/web";
import { demo } from "./messages.ts";
import "./styles/index.css";

const app = document.getElementById("app");
const params = new URL(location.href).searchParams;
const code = params.get("code");
const state = params.get("state");
if (location.search) history.replaceState(null, "", "/");
const language = navigator.language;
document.documentElement.dir = /^(ar|fa|he|ur)(-|$)/i.test(language) ? "rtl" : "ltr";

if (app && code && state && !demo) {
  // An authorization window hands the short-lived code back to the caller. Only its worker has PKCE.
  if (/^[\w-]{43}$/.test(state) && code.length <= 4096 && globalThis.BroadcastChannel) {
    const channel = new BroadcastChannel("sillok-account");
    channel.postMessage({ code, state });
    channel.close();
    app.textContent = "Return to the original Sillok tab to finish signing in.";
    window.close();
  } else app.textContent = "Unable to finish signing in. Return to Sillok and try again.";
} else if (app) {
  if (!demo && import.meta.env.PROD && "serviceWorker" in navigator) {
    void navigator.serviceWorker.register("/service.js", { scope: "/", type: "module", updateViaCache: "none" })
      .catch(() => { document.documentElement.dataset["offline"] = "unavailable"; });
  }
  void import("./root.tsx").then(({ Root }) => render(() => <Root />, app)).catch(() => {
    app.textContent = "Sillok could not start. Reload when you have a network connection.";
  });
}
