import { strict as assert } from "node:assert";
import { test } from "node:test";
import { active, hour, hours, Lifetime, validId } from "../src/lifetime.ts";

test("browser trust has a fixed, validated deadline including sleep and clock rollback", () => {
  const issued = 1_750_000_000_000;
  const grant = { issued, id: crypto.randomUUID(), until: issued + 24 * hour };
  assert.equal(validId(grant.id), true);
  for (const id of ["", "root", "unlock/", 1, {}, null, "a".repeat(100)]) assert.equal(validId(id), false);
  for (const duration of hours) {
    const entry = { ...grant, until: issued + duration * hour };
    assert.equal(active(entry, issued - 1), false);
    assert.equal(active(entry, issued), true);
    assert.equal(active(entry, entry.until - 1), true);
    assert.equal(active(entry, entry.until), false);
  }
  for (const until of [NaN, Infinity, issued, issued + 10, issued + hour * 25]) {
    assert.equal(active({ ...grant, until }, issued), false);
  }
  const expired = new Lifetime({ ...grant, issued: 1, until: 1 + hour });
  assert.throws(() => expired.check(), /unlock_expired/);
});
