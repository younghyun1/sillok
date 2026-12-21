import { strict as assert } from "node:assert";
import { test } from "node:test";
import { rate, shift, week } from "../src/calendar.ts";
import { Lines, notice } from "../src/worker/notices.ts";
import { limit, records, rootBytes, signature } from "../src/worker/files.ts";
import { Serial } from "../src/worker/serial.ts";

test("calendar navigation uses civil days across leap years and clock transitions", () => {
  assert.equal(shift("2028-03-01", -1), "2028-02-29");
  assert.equal(shift("2026-03-08", 1), "2026-03-09");
  assert.equal(week("2026-12-20", 1)[0], "2026-12-14");
  assert.equal(week("2026-12-20", 0)[6], "2026-12-26");
  assert.equal(rate({ done: 3, missed: 2 }), "60%");
  assert.equal(rate({ done: 0, missed: 0 }), "No opportunities");
});

test("WebTransport notices survive fragmentation and reject excess data", () => {
  const stream = new Lines();
  const hints: string[] = [];
  const encoder = new TextEncoder();
  for (const part of ['{"type":"re', 'ady"}\n{"type":"changed"}\n{"type":', '"applied"}\n'])
    stream.feed(encoder.encode(part), hint => hints.push(hint));
  assert.deepEqual(hints, ["ready", "changed", "applied"]);
  assert.throws(() => notice('{"type":"invented"}'));
  assert.throws(() => stream.feed(new Uint8Array(2048), () => {}));
});

test("backup imports require a complete record and enforce size limits", async () => {
  async function collect(content: string): Promise<string[]> {
    const out: string[] = [];
    for await (const item of records(new Blob([content]))) out.push(item);
    return out;
  }
  assert.deepEqual(await collect(signature + "\nhead\nblock\n"), ["head", "block"]);
  await assert.rejects(collect(signature + "\nhead\nblock"));
  await assert.rejects(collect(signature + "\nhead\n" + "a".repeat(25 * 1024) + "\n"));
  const packed = "m".repeat(rootBytes);
  const many = await collect(signature + "\n" + packed + "\n" + "b\n".repeat(limit));
  assert.equal(many.length, limit + 1);
  await assert.rejects(collect(signature + "\n" + packed + "z\nb\n"));
  await assert.rejects(collect(signature + "\nhead\n" + "b\n".repeat(limit + 1)));
  await assert.rejects(collect("unknown\nhead\nblock\n"));
});

test("the single writer bounds backpressure and releases after a failed mutation", async () => {
  const writer = new Serial(2);
  const gate = Promise.withResolvers<void>();
  const first = writer.run(async () => { await gate.promise; throw new Error("busy"); });
  const second = writer.run(async () => 2);
  await assert.rejects(writer.run(async () => 3));
  gate.resolve();
  await assert.rejects(first);
  assert.equal(await second, 2);
  assert.equal(await writer.run(async () => 4), 4);
});
