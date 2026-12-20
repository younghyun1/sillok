import { chromium, expect, test, type Browser } from "@playwright/test";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { readFile } from "node:fs/promises";
import { stripTypeScriptTypes } from "node:module";
import { isAbsolute } from "node:path";
import { createInterface } from "node:readline";
import type { Setup, Trace } from "./paired/client.ts";
import { counters, summary } from "./paired/processes.ts";

const exe = process.env["SILLOK_TRANSPORT"];
const samples = Number(process.env["SILLOK_SAMPLES"] ?? "16");
const idle = Number(process.env["SILLOK_IDLE"] ?? "0");
const pause = (ms: number) => new Promise<void>(resolve => setTimeout(resolve, ms));
type Provision = Omit<Setup, "quic" | "idle" | "uploads"> & { origin: string; session: string; uploads: unknown[] };

/** Production worker code is loaded as a module. Only the static synthetic shell is intercepted. */
async function collect(browser: Browser, fixture: Provision, quic: boolean) {
  const { origin, session, uploads, ...shared } = fixture;
  if (!/^https:\/\/127\.0\.0\.1:\d+$/.test(origin)) throw new Error("Loopback required");
  const context = await browser.newContext({ ignoreHTTPSErrors: true, serviceWorkers: "block" });
  await context.addCookies([{ name: "__Host-sillok", value: session, url: origin + "/",
    secure: true, httpOnly: true, sameSite: "Strict" }]);
  for (const path of ["tests/paired/client.ts", "src/worker/live.ts", "src/worker/http.ts", "src/worker/notices.ts"]) {
    const body = stripTypeScriptTypes(await readFile(path, "utf-8"));
    await context.route(origin + "/" + path, route => route.fulfill({ contentType: "text/javascript", body }));
  }
  const page = await context.newPage();
  await page.route(origin + "/", route => route.fulfill({ contentType: "text/html", body: "<title>Sillok transport lab</title>" }));
  await page.goto(origin + "/");
  let before, after;
  let requests = 0;
  context.on("request", r => { if (r.url().startsWith(origin + "/v2/")) requests++; });
  let idleRequests = 0;
  await page.exposeFunction("settled", async () => {
    const start = requests;
    before = await counters(browser);
    await pause(idle * 1000);
    after = await counters(browser);
    idleRequests = requests - start;
  });
  const setup: Setup = { ...shared, quic, idle, uploads: uploads.map(value => JSON.stringify(value)) };
  const trace = await page.evaluate((options: Setup) => new Promise<Trace>((resolve, reject) => {
    const worker = new Worker("/tests/paired/client.ts", { type: "module" });
    worker.onerror = ev => reject(new Error("Worker failed: " + ev.message));
    worker.onmessage = (ev: MessageEvent<{ phase: string; trace: Trace; code: string }>) => {
      if (ev.data.phase === "idle") {
        const view = window as Window & { settled?: () => Promise<void> };
        if (!view.settled) return reject(new Error("Missing observer"));
        void view.settled().then(() => worker.postMessage(true), reject);
      } else {
        worker.terminate();
        if (ev.data.phase === "done") resolve(ev.data.trace);
        else reject(new Error(ev.data.code));
      }
    };
    worker.postMessage(options);
  }), setup);
  expect(idleRequests).toBe(0);
  expect(trace.download).toHaveLength(samples);
  expect(trace.protocols).toContain("h2");
  return { channel: quic ? "webtransport" : "sse", browser: browser.version(),
    protocol: trace.protocols, browserNegotiatedGroup: null, idleSeconds: idle, before, after, idleRequests,
    ready: summary(trace.ready), current: summary(trace.current), hint: summary(trace.hint), download: summary(trace.download) };
}

async function trial(path: string, quic: boolean) {
  const fixture = spawn(path, ["browser", "--samples", String(samples)], { stdio: ["pipe", "pipe", "inherit"] });
  const exit = once(fixture, "exit");
  const rows = createInterface({ input: fixture.stdout });
  let done = false;
  let browser: Browser | undefined;
  try {
    const first = await rows[Symbol.asyncIterator]().next();
    if (first.done) throw new Error("Lab stopped before setup");
    const settings = JSON.parse(first.value) as Provision;
    browser = await chromium.launch({ args: ["--disable-gpu"] });
    const report = await collect(browser, settings, quic);
    done = true;
    return report;
  } finally {
    rows.close();
    fixture.stdin.end(done ? "1" : "0");
    await browser?.close();
    const [status] = await exit;
    if (done) expect(status).toBe(0);
  }
}

test("real Chromium HTTP/2 and WebTransport feeds sustain durable changes", async ({ browserName }) => {
  test.skip(!exe || browserName !== "chromium");
  if (!exe || !isAbsolute(exe) || !Number.isInteger(samples) || samples < 1 || samples > 100 ||
      !Number.isInteger(idle) || idle < 0 || idle > 420) throw new Error("Invalid trial setup");
  test.setTimeout(1_800_000);
  const order = process.env["SILLOK_REVERSE"] === "1" ? [true, false] : [false, true];
  for (const quic of order) {
    const report = await trial(exe, quic);
    console.log("SILLOK_WEB_TRIAL " + JSON.stringify(report));
  }
});
