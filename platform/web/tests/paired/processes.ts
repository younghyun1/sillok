import type { Browser } from "@playwright/test";
import { readFile, readdir } from "node:fs/promises";

function field(text: string, name: string): number {
  const raw = text.split("\n").find(row => row.startsWith(name + ":"))?.split(/\s+/)[1];
  if (!raw) throw new Error("Missing counter " + name);
  return Number(raw);
}

/** Chromium reports CPU seconds. Separate Linux private resident memory and per-thread context switches. */
async function linux(pid: number) {
  if (process.platform !== "linux") return null;
  const base = "/proc/" + pid;
  try {
    const memory = await readFile(base + "/smaps_rollup", "utf8");
    const threads = await readdir(base + "/task");
    let voluntary = 0, involuntary = 0;
    for (const tid of threads) {
      const status = await readFile(base + "/task/" + tid + "/status", "utf8");
      voluntary += field(status, "voluntary_ctxt_switches");
      involuntary += field(status, "nonvoluntary_ctxt_switches");
    }
    return { rssKib: field(memory, "Rss"), privateKib: field(memory, "Private_Clean") + field(memory, "Private_Dirty"),
      voluntary, involuntary };
  } catch { return null; }
}

export async function counters(browser: Browser) {
  const connection = await browser.newBrowserCDPSession();
  try {
    const { processInfo } = await connection.send("SystemInfo.getProcessInfo");
    return await Promise.all(processInfo.map(async ({ id, type, cpuTime }) => ({
      id, type, cpuTime, linux: await linux(id),
    })));
  } finally { await connection.detach(); }
}

export function summary(ms: number[]) {
  const sorted = [...ms].sort((a, b) => a - b);
  const rank = (n: number) => sorted[Math.ceil(n * ms.length / 100) - 1];
  return { ms, p50: rank(50), p95: ms.length >= 20 ? rank(95) : null, p99: ms.length >= 100 ? rank(99) : null, max: rank(100) };
}
