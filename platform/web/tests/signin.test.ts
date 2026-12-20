import { strict as assert } from "node:assert";
import { test } from "node:test";
import { callback } from "../src/signin/api.ts";

test("approval only returns to the exact native callback for this request", () => {
  const state = "a".repeat(43);
  const args = `?state=${state}&code=${"b".repeat(43)}`;
  const mobile = "sillok://account/callback" + args;
  const desktop = "http://127.0.0.1:41020/callback" + args;
  assert.equal(callback(mobile, state, "mobile"), mobile);
  assert.equal(callback(desktop, state, "desktop"), desktop);
  assert.throws(() => callback(mobile, state, "desktop"));
  assert.throws(() => callback(desktop, state, "web"));
  assert.throws(() => callback(mobile, null, null));
  assert.throws(() => callback(mobile, "x".repeat(43), "mobile"));
  assert.throws(() => callback(desktop + "&extra=1", state, "desktop"));
  assert.throws(() => callback(desktop.replace(":41020", ":22"), state, "desktop"));
  assert.throws(() => callback(desktop.replace("127.0.0.1", "localhost"), state, "desktop"));
  assert.throws(() => callback(mobile.replace("account", "elsewhere"), state, "mobile"));
});
