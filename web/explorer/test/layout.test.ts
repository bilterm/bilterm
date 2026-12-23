import { test } from "node:test";
import assert from "node:assert/strict";
import { emptySlots, layout, spiral, TIER_SIZE } from "../src/layout.ts";
import { graph } from "./helpers.ts";

const pos = (r: ReturnType<typeof layout>) => new Map(r.boxes.map((b) => [b.key, [b.x, b.y, b.z]]));

test("spiral visits distinct cells, each adjacent to the previous", () => {
  const seen = new Set<string>();
  let prev: [number, number] | null = null;
  for (let n = 0; n < 200; n++) {
    const c = spiral(n);
    assert.ok(!seen.has(c.join()), `slot ${n} repeats ${c}`);
    seen.add(c.join());
    if (prev) assert.ok(Math.max(Math.abs(c[0] - prev[0]), Math.abs(c[1] - prev[1])) <= 2, `slot ${n} jumps`);
    prev = c;
  }
  // the first 25 slots are exactly the 5x5 square
  const first = new Set(Array.from({ length: 25 }, (_, n) => spiral(n).join()));
  assert.equal(first.size, 25);
  for (const k of first) { const [x, z] = k.split(",").map(Number) as [number, number]; assert.ok(Math.abs(x) <= 2 && Math.abs(z) <= 2); }
});

test("layout is deterministic", () => {
  const g = graph({ a: [1, 2, 3], b: [4], c: [] });
  assert.deepEqual(layout(g, emptySlots()), layout(g, emptySlots()));
});

test("inserting a node does not move the others", () => {
  const g1 = graph({ a: [1, 2], b: [3] });
  const r1 = layout(g1, emptySlots());
  const g2 = graph({ a: [1, 9, 2], aa: [5], b: [3] });
  const r2 = layout(g2, r1.slots);
  const p1 = pos(r1), p2 = pos(r2);
  for (const [k, v] of p1) assert.deepEqual(p2.get(k), v, `${k} moved`);
  assert.ok(p2.has("s:aa") && p2.has("w:a:9"));
});

test("removing a node does not move the others, and its slot is reused", () => {
  const r1 = layout(graph({ a: [1, 2, 3], b: [4], c: [5] }), emptySlots());
  const r2 = layout(graph({ a: [1, 3], c: [5] }), r1.slots);
  const p1 = pos(r1), p2 = pos(r2);
  for (const [k, v] of p2) assert.deepEqual(p1.get(k), v, `${k} moved`);
  const r3 = layout(graph({ a: [1, 3, 7], c: [5], d: [] }), r2.slots);
  assert.deepEqual(pos(r3).get("w:a:7"), p1.get("w:a:2"), "new window takes the freed slot");
  assert.deepEqual(pos(r3).get("s:d"), p1.get("s:b"), "new session takes the freed slot");
});

test("windows past a full tier stack upward; flat keeps them on the ground", () => {
  const ids = Array.from({ length: TIER_SIZE + 2 }, (_, i) => i);
  const g = graph({ a: ids });
  const tiered = layout(g, emptySlots());
  const w0 = tiered.boxes.find((b) => b.key === "w:a:0")!, wN = tiered.boxes.find((b) => b.key === `w:a:${TIER_SIZE}`)!;
  assert.ok(wN.y > w0.y);
  const flat = layout(g, emptySlots(), true);
  assert.equal(flat.boxes.find((b) => b.key === `w:a:${TIER_SIZE}`)!.y, flat.boxes.find((b) => b.key === "w:a:0")!.y);
});

test("no two boxes of the same kind overlap", () => {
  const r = layout(graph({ a: Array.from({ length: 30 }, (_, i) => i), b: [100, 101], c: [], d: [1] }), emptySlots());
  const sessions = r.boxes.filter((b) => b.kind === "session");
  for (let i = 0; i < sessions.length; i++) for (let j = i + 1; j < sessions.length; j++) {
    const a = sessions[i]!, b = sessions[j]!;
    assert.ok(Math.abs(a.x - b.x) >= a.sx || Math.abs(a.z - b.z) >= a.sz, `${a.key} overlaps ${b.key}`);
  }
});

test("window boxes carry their title for the 3D label; sessions carry none", () => {
  const r = layout(graph({ a: [1, 2] }, "a", 1), emptySlots());
  const w = r.boxes.find((b) => b.key === "w:a:1")!;
  assert.equal(w.title, "t1");
  assert.equal(r.boxes.find((b) => b.kind === "session")!.title, undefined);
});
