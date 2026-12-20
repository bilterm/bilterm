import { test } from "node:test";
import assert from "node:assert/strict";
import { ariaAttrs, itemText, navigate, visibleItems } from "../src/tree.ts";
import { currentKey, diffGraphs, parseGraph, targetOf } from "../src/model.ts";
import { graph } from "./helpers.ts";

const g = graph({ main: [1, 2], work: [3], empty: [] }, "main", 2);

test("rows: sessions then their windows, with levels and set positions", () => {
  const rows = visibleItems(g, new Set(), "");
  assert.deepEqual(rows.map((r) => r.key), ["s:main", "w:main:1", "w:main:2", "s:work", "w:work:3", "s:empty"]);
  assert.deepEqual(rows.map((r) => r.level), [1, 2, 2, 1, 2, 1]);
  const w2 = rows[2]!;
  assert.equal(w2.setSize, 2);
  assert.equal(w2.posInSet, 2);
  assert.equal(w2.parentKey, "s:main");
});

test("ARIA: roles, levels, expanded only on parents, roving tabindex, aria-current on the focused window", () => {
  const rows = visibleItems(g, new Set(), "");
  const a = ariaAttrs(rows[0]!, true);
  assert.equal(a["role"], "treeitem");
  assert.equal(a["aria-level"], "1");
  assert.equal(a["aria-expanded"], "true");
  assert.equal(a["tabindex"], "0");
  assert.equal(a["aria-current"], undefined, "session is not current while one of its windows is focused");
  assert.equal(ariaAttrs(rows[2]!, false)["aria-current"], "true");
  assert.equal(ariaAttrs(rows[2]!, false)["tabindex"], "-1");
  assert.equal(ariaAttrs(rows[2]!, false)["aria-expanded"], undefined);
  assert.equal(ariaAttrs(rows[5]!, false)["aria-expanded"], undefined, "a session without windows is a leaf");
});

test("current and parked state is carried by text, not colour", () => {
  const rows = visibleItems(g, new Set(), "");
  assert.match(itemText(rows[2]!), /^\u25cf .*current$/);
  const parked = { ...g, sessions: g.sessions.map((s) => (s.name === "work" ? { ...s, live: false } : s)) };
  assert.match(itemText(visibleItems(parked, new Set(), "")[3]!), /^\u25cb work/);
});

test("collapse hides children; filter keeps a session whose window matches", () => {
  assert.deepEqual(visibleItems(g, new Set(["s:main"]), "").map((r) => r.key), ["s:main", "s:work", "w:work:3", "s:empty"]);
  assert.deepEqual(visibleItems(g, new Set(), "t3").map((r) => r.key), ["s:work", "w:work:3"]);
  assert.deepEqual(visibleItems(g, new Set(), "EMP").map((r) => r.key), ["s:empty"]);
});

test("keyboard: arrows, home/end, expand/collapse, parent, activate", () => {
  const rows = visibleItems(g, new Set(), "");
  assert.deepEqual(navigate(rows, "s:main", "ArrowDown"), { type: "move", key: "w:main:1" });
  assert.deepEqual(navigate(rows, "s:main", "ArrowUp"), { type: "move", key: "s:main" });
  assert.deepEqual(navigate(rows, "s:main", "End"), { type: "move", key: "s:empty" });
  assert.deepEqual(navigate(rows, "w:main:2", "Home"), { type: "move", key: "s:main" });
  assert.deepEqual(navigate(rows, "s:main", "ArrowLeft"), { type: "collapse", key: "s:main" });
  assert.deepEqual(navigate(rows, "w:main:2", "ArrowLeft"), { type: "move", key: "s:main" });
  assert.deepEqual(navigate(rows, "s:main", "ArrowRight"), { type: "move", key: "w:main:1" });
  const closed = visibleItems(g, new Set(["s:main"]), "");
  assert.deepEqual(navigate(closed, "s:main", "ArrowRight"), { type: "expand", key: "s:main" });
  assert.deepEqual(navigate(rows, "w:main:1", "Enter"), { type: "activate", key: "w:main:1" });
  assert.deepEqual(navigate(rows, "w:main:1", " "), { type: "activate", key: "w:main:1" });
  assert.deepEqual(navigate(rows, "w:main:1", "x"), { type: "none" });
  assert.deepEqual(navigate([], null, "ArrowDown"), { type: "none" });
});

test("keys round-trip, including session names that contain colons", () => {
  assert.deepEqual(targetOf("w:a:b:7"), { session: "a:b", window: 7 });
  assert.deepEqual(targetOf("s:a:b"), { session: "a:b" });
  assert.equal(targetOf("w:x"), null);
  assert.equal(targetOf("zzz"), null);
});

test("parseGraph accepts the host payload and rejects anything else", () => {
  const ok = parseGraph({ epoch: "1", active_session: "main", active_window: 2, sessions: [{ name: "main", parent: null, active: true, live: true, windows: [{ id: 2, title: "sh", focused: true }] }] });
  assert.equal(ok?.sessions[0]?.windows[0]?.title, "sh");
  assert.equal(currentKey(ok!), "w:main:2");
  assert.equal(parseGraph({ epoch: "1", unchanged: true }), null);
  assert.equal(parseGraph({ epoch: "1", sessions: [{ name: 3, windows: [] }] }), null);
  assert.equal(parseGraph({ epoch: "1", sessions: [{ name: "a", windows: [{ id: "1", title: "x" }] }] }), null);
  assert.equal(parseGraph(null), null);
  assert.equal(parseGraph([]), null);
});

test("diff reports added, removed and changed keys", () => {
  const d = diffGraphs(graph({ a: [1, 2] }), graph({ a: [2, 3], b: [] }, "b"));
  assert.deepEqual(d.added.sort(), ["s:b", "w:a:3"]);
  assert.deepEqual(d.removed, ["w:a:1"]);
  assert.deepEqual(d.changed, ["s:a"]);
});
