import { test } from "node:test";
import assert from "node:assert/strict";
import { ApiError, connect, nextDelay } from "../src/api.ts";
import type { Fetch } from "../src/api.ts";
import { readPrefs, makeAnnouncer } from "../src/a11y.ts";
import { palette } from "../src/theme.ts";
import { webglAvailable } from "../src/scene.ts";

type Call = { url: string; headers: Record<string, string>; body: any };
function fake(replies: Array<{ status?: number; json: unknown } | Error>): { f: Fetch; calls: Call[] } {
  const calls: Call[] = [];
  const f: Fetch = async (url, init) => {
    calls.push({ url, headers: init.headers, body: JSON.parse(init.body) });
    const r = replies.shift();
    if (!r) throw new Error("unexpected call");
    if (r instanceof Error) throw r;
    const status = r.status ?? 200;
    return { ok: status < 400, status, json: async () => r.json };
  };
  return { f, calls };
}
const G = { epoch: "e1", active_session: "m", active_window: 1, sessions: [{ name: "m", parent: null, active: true, live: true, windows: [{ id: 1, title: "sh", focused: true }] }] };

test("nonce is exchanged once; the token is sent only as a bearer header; epoch is reused as `since`", async () => {
  const { f, calls } = fake([{ json: { token: "tok" } }, { json: { result: G } }, { json: { result: { epoch: "e1", unchanged: true } } }]);
  const api = await connect("nonce1", f);
  assert.equal(calls[0]!.url, "session");
  assert.deepEqual(calls[0]!.body, { nonce: "nonce1" });
  assert.equal(calls[0]!.headers["Authorization"], undefined);
  assert.equal((await api.graph())?.epoch, "e1");
  assert.equal(calls[1]!.headers["Authorization"], "Bearer tok");
  assert.equal(calls[1]!.url, "rpc");
  assert.deepEqual(calls[1]!.body.params, {});
  assert.equal(await api.graph(), null);
  assert.deepEqual(calls[2]!.body.params, { since: "e1" });
});

test("focus sends session, and window only when given", async () => {
  const { f, calls } = fake([{ json: { token: "t" } }, { json: { result: {} } }, { json: { result: {} } }]);
  const api = await connect("n", f);
  await api.focus({ session: "a" });
  await api.focus({ session: "a", window: 4 });
  assert.equal(calls[1]!.body.method, "explorer.focus");
  assert.deepEqual(calls[1]!.body.params, { session: "a" });
  assert.deepEqual(calls[2]!.body.params, { session: "a", window: 4 });
});

test("empty, used or expired nonce is a fatal, readable error", async () => {
  await assert.rejects(connect(null, fake([]).f), (e: ApiError) => e.fatal && /Reopen/.test(e.message));
  await assert.rejects(connect("x", fake([{ status: 401, json: { error: "nonce is invalid, used or expired" } }]).f), (e: ApiError) => e.fatal && /used or expired/.test(e.message));
});

test("host errors and network errors are non-fatal and readable", async () => {
  const { f } = fake([{ json: { token: "t" } }, { json: { error: { message: "unknown session" } } }, new Error("boom"), { json: { result: { nope: 1 } } }]);
  const api = await connect("n", f);
  await assert.rejects(api.focus({ session: "zz" }), (e: ApiError) => !e.fatal && e.message === "unknown session");
  await assert.rejects(api.graph(), (e: ApiError) => !e.fatal && /Cannot reach/.test(e.message));
  await assert.rejects(api.graph(), (e: ApiError) => !e.fatal && /does not understand/.test(e.message));
});

test("a revoked token mid-session is fatal", async () => {
  const { f } = fake([{ json: { token: "t" } }, { status: 401, json: { error: "bad token" } }]);
  const api = await connect("n", f);
  await assert.rejects(api.graph(), (e: ApiError) => e.fatal);
});

test("polling backs off and is capped", () => {
  assert.deepEqual([0, 1, 2, 3, 9].map(nextDelay), [2000, 4000, 8000, 10000, 10000]);
});

test("preferences come from media queries; announcer drops repeats; palette follows prefs", () => {
  const p = readPrefs((q) => ({ matches: q.includes("reduce") || q.includes("forced") }));
  assert.deepEqual(p, { reducedMotion: true, forcedColors: true, dark: false });
  assert.equal(palette(p).current, 0xffff00);
  assert.notEqual(palette({ ...p, forcedColors: false, dark: true }).background, palette({ ...p, forcedColors: false, dark: false }).background);
  const el = { textContent: "" } as unknown as HTMLElement;
  let writes = 0;
  Object.defineProperty(el, "textContent", { set() { writes++; }, get() { return ""; } });
  const say = makeAnnouncer(el);
  say("a"); say("a"); say("b");
  assert.equal(writes, 2);
});

test("no WebGL: detection is false (the tree is then the whole page)", () => {
  const none = { createElement: () => ({ getContext: () => null }) } as unknown as Document;
  const throws = { createElement: () => ({ getContext: () => { throw new Error("x"); } }) } as unknown as Document;
  assert.equal(webglAvailable(none), false);
  assert.equal(webglAvailable(throws), false);
  assert.equal(webglAvailable({ createElement: () => ({ getContext: () => ({}) }) } as unknown as Document), true);
});
