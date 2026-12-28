import { strict as assert } from "node:assert";
import { test } from "node:test";
import { newReminder } from "../src/chime.ts";

test("redraws and dismissals are silent, a new handle rings once per batch", () => {
  const prior = new Set(["a", "b"]);
  const alert = { handle: "a", title: null, fire: 0 };
  assert.equal(newReminder(prior, []), false);
  assert.equal(newReminder(prior, [alert]), false);
  assert.equal(newReminder(prior, [alert, { ...alert, handle: "c" }]), true);
});
