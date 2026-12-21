import { defineConfig } from "@playwright/test";

const paired = Boolean(process.env["SILLOK_TRANSPORT"]);
const archive = Boolean(process.env["SILLOK_ARCHIVE_LAB"]);
const url = paired || archive ? "https://127.0.0.1:9" : process.env["SILLOK_PREVIEW"] ?? "";
const deployment = /^https:\/\/(?:app|tasks)\.sillok\.test:\d+$/.test(url);
if (!deployment && !/^https:\/\/(?:127\.0\.0\.1|localhost):\d+$/.test(url))
  throw new Error("Set SILLOK_PREVIEW to a disposable sillok-lab preview URL.");

// Chromium fetches service workers in a separate process. Trust exactly the
// disposable HTTPS fixture there without changing the system trust store.
const labKey = process.env["SILLOK_PREVIEW_SPKI"];
if (labKey && !/^[a-zA-Z0-9+/]{43}=$/.test(labKey))
  throw new Error("Expected a base64 SHA-256 public key fingerprint.");
const chromeArgs = ["--disable-gpu"];
if (deployment) {
  if (!labKey) throw new Error("A local deployment test needs the disposable certificate fingerprint.");
  chromeArgs.push(`--host-resolver-rules=MAP ${new URL(url).hostname} 127.0.0.1`, "--no-proxy-server");
}
if (labKey && !paired) chromeArgs.push("--ignore-certificate-errors-spki-list=" + labKey);

export default defineConfig({
  testDir: "tests", testMatch: paired ? "paired.spec.ts" : archive ? "archive.spec.ts" : ["storage.spec.ts", "vault.spec.ts", "trusted.spec.ts", "journal.spec.ts", "chores.spec.ts", "navigation.spec.ts"], workers: 1,
  timeout: 240_000, expect: { timeout: 60_000 },
  reporter: [["list"]], preserveOutput: "failures-only",
  use: {
    actionTimeout: 20_000, navigationTimeout: 30_000,
    baseURL: url, ignoreHTTPSErrors: !deployment, screenshot: "only-on-failure",
    viewport: { width: 1360, height: 900 }, reducedMotion: "reduce",
  },
  projects: [
    { name: "chromium", use: { browserName: "chromium" as const, launchOptions: { args: chromeArgs } } },
    { name: "firefox", use: { browserName: "firefox" as const } },
    { name: "webkit", use: { browserName: "webkit" as const } },
  ].filter(project => !deployment || project.name === "chromium"),
});
