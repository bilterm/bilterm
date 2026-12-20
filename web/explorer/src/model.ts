// Graph model: the explorer.graph payload, its validation, and selection state. No DOM here.

export interface WindowNode {
  id: number;
  title: string;
  focused: boolean;
}

export interface SessionNode {
  name: string;
  parent: string | null;
  active: boolean;
  live: boolean;
  windows: WindowNode[];
}

export interface Graph {
  epoch: string;
  activeSession: string;
  activeWindow: number;
  sessions: SessionNode[];
}

/** Keys: `s:<name>` for a session, `w:<name>:<id>` for a window. Names may contain `:`, ids do not. */
export const sessionKey = (name: string): string => `s:${name}`;
export const windowKey = (name: string, id: number): string => `w:${name}:${id}`;

export type Target = { session: string; window?: number };

export function targetOf(key: string): Target | null {
  if (key.startsWith("s:")) return { session: key.slice(2) };
  if (key.startsWith("w:")) {
    const i = key.lastIndexOf(":");
    const id = Number(key.slice(i + 1));
    if (i > 1 && Number.isInteger(id)) return { session: key.slice(2, i), window: id };
  }
  return null;
}

const isObj = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);

/** Strict parse of an untrusted payload. Returns null when it is not a graph (`unchanged` replies included). */
export function parseGraph(v: unknown): Graph | null {
  if (!isObj(v) || typeof v["epoch"] !== "string" || !Array.isArray(v["sessions"])) return null;
  const sessions: SessionNode[] = [];
  for (const s of v["sessions"]) {
    if (!isObj(s) || typeof s["name"] !== "string" || !Array.isArray(s["windows"])) return null;
    const windows: WindowNode[] = [];
    for (const w of s["windows"]) {
      if (!isObj(w) || typeof w["id"] !== "number" || typeof w["title"] !== "string") return null;
      windows.push({ id: w["id"], title: w["title"], focused: w["focused"] === true });
    }
    sessions.push({
      name: s["name"],
      parent: typeof s["parent"] === "string" ? s["parent"] : null,
      active: s["active"] === true,
      live: s["live"] === true,
      windows,
    });
  }
  return {
    epoch: v["epoch"],
    activeSession: typeof v["active_session"] === "string" ? v["active_session"] : "",
    activeWindow: typeof v["active_window"] === "number" ? v["active_window"] : -1,
    sessions,
  };
}

/** The session or window the user is working in now. */
export function currentKey(g: Graph): string | null {
  const s = g.sessions.find((x) => x.active);
  if (!s) return null;
  const w = s.windows.find((x) => x.focused);
  return w ? windowKey(s.name, w.id) : sessionKey(s.name);
}

export interface Diff {
  added: string[];
  removed: string[];
  changed: string[];
}

function flatten(g: Graph): Map<string, string> {
  const m = new Map<string, string>();
  for (const s of g.sessions) {
    m.set(sessionKey(s.name), `${s.parent ?? ""}|${s.active}|${s.live}`);
    for (const w of s.windows) m.set(windowKey(s.name, w.id), `${w.title}|${w.focused && s.active}`);
  }
  return m;
}

export function diffGraphs(a: Graph | null, b: Graph): Diff {
  const before = a ? flatten(a) : new Map<string, string>();
  const after = flatten(b);
  const d: Diff = { added: [], removed: [], changed: [] };
  for (const [k, v] of after) {
    const old = before.get(k);
    if (old === undefined) d.added.push(k);
    else if (old !== v) d.changed.push(k);
  }
  for (const k of before.keys()) if (!after.has(k)) d.removed.push(k);
  return d;
}

/** Case-insensitive substring match on a node's visible text. */
export const matches = (text: string, filter: string): boolean =>
  filter === "" || text.toLowerCase().includes(filter.toLowerCase());

export const windowLabel = (w: WindowNode): string => (w.title === "" ? `window ${w.id}` : w.title);
