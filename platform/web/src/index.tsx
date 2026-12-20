import { render } from "@solidjs/web";
import { demo } from "./messages.ts";
import "./styles/index.css";

const app = document.getElementById("app");
if (location.search) history.replaceState(null, "", "/");
const language = navigator.language;
document.documentElement.dir = /^(ar|fa|he|ur)(-|$)/i.test(language) ? "rtl" : "ltr";

if (app) {
  if (!demo && import.meta.env.PROD && "serviceWorker" in navigator) {
    void navigator.serviceWorker.register("/service.js", { scope: "/", type: "module", updateViaCache: "none" })
      .catch(() => { document.documentElement.dataset["offline"] = "unavailable"; });
  }
  void import("./root.tsx").then(({ Root }) => render(() => <Root />, app)).catch(() => {
    app.textContent = "Sillok could not start. Reload when you have a network connection.";
  });
}
