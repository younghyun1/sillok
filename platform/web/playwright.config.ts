import { defineConfig } from "@playwright/test";

const url = process.env["SILLOK_PREVIEW"] ?? "";
if (!/^https:\/\/127\.0\.0\.1:\d+$/.test(url))
  throw new Error("Set SILLOK_PREVIEW to a disposable sillok-lab preview URL.");

export default defineConfig({
  testDir: "tests", testMatch: "*.spec.ts", workers: 1,
  timeout: 240_000, expect: { timeout: 60_000 },
  reporter: [["list"]], preserveOutput: "failures-only",
  use: {
    baseURL: url, ignoreHTTPSErrors: true, screenshot: "only-on-failure",
    viewport: { width: 1360, height: 900 }, reducedMotion: "reduce",
  },
  projects: [
    { name: "chromium", use: { browserName: "chromium", launchOptions: { args: ["--disable-gpu"] } } },
    { name: "firefox", use: { browserName: "firefox" } },
    { name: "webkit", use: { browserName: "webkit" } },
  ],
});
