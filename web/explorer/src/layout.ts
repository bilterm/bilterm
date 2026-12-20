// Pure, deterministic layout. Sessions are platforms on a square spiral of fixed-size cells; windows
// are cards on their platform. Slots are remembered between calls, so inserting or removing a node
// never moves any other node: a new node takes the lowest free slot, a removed node frees its slot.
import type { Graph } from "./model.ts";
import { sessionKey, windowKey, windowLabel } from "./model.ts";

export const CELL = 16; // world units between platform centres
export const COLS = 4; // window columns per tier
export const TIER_SIZE = 16; // windows per tier (COLS x 4 rows)
const PLATFORM = 14;
const PAD = 1.8;

export interface Slots {
  sessions: Record<string, number>;
  windows: Record<string, Record<number, number>>;
}

export const emptySlots = (): Slots => ({ sessions: {}, windows: {} });

export interface Box {
  key: string;
  kind: "session" | "window";
  session: string;
  window?: number;
  /** Window title (windows only), drawn as the 3D label of the current window. */
  title?: string;
  x: number;
  y: number;
  z: number;
  sx: number;
  sy: number;
  sz: number;
}

/** Slot n -> cell on a square spiral from the origin: 0:(0,0) 1:(1,0) 2:(1,1) 3:(0,1) 4:(-1,1) ... */
export function spiral(n: number): [number, number] {
  if (n === 0) return [0, 0];
  const ring = Math.ceil((Math.sqrt(n + 1) - 1) / 2);
  const side = 2 * ring;
  const first = (2 * ring - 1) ** 2; // first slot index of this ring
  const t = n - first;
  const e = Math.floor(t / side);
  const o = t % side;
  switch (e) {
    case 0: return [ring, -ring + 1 + o];
    case 1: return [ring - 1 - o, ring];
    case 2: return [-ring, ring - 1 - o];
    default: return [-ring + 1 + o, -ring];
  }
}

function assign<K extends string | number>(prev: Record<K, number>, names: readonly K[]): Record<K, number> {
  const next = {} as Record<K, number>;
  const live = new Set<K>(names);
  const used = new Set<number>();
  for (const n of names) {
    const s = prev[n];
    if (s !== undefined && live.has(n)) {
      next[n] = s;
      used.add(s);
    }
  }
  let free = 0;
  for (const n of names) {
    if (next[n] !== undefined) continue;
    while (used.has(free)) free++;
    next[n] = free;
    used.add(free);
  }
  return next;
}

export interface LayoutResult {
  boxes: Box[];
  slots: Slots;
}

/** `flat` puts every tier on the ground, nudged diagonally so a lower tier stays visible from above. */
export function layout(g: Graph, prev: Slots, flat = false): LayoutResult {
  const sessions = assign(prev.sessions, g.sessions.map((s) => s.name));
  const windows: Slots["windows"] = {};
  const boxes: Box[] = [];
  for (const s of g.sessions) {
    const [cx, cz] = spiral(sessions[s.name] ?? 0);
    const ox = cx * CELL;
    const oz = cz * CELL;
    boxes.push({ key: sessionKey(s.name), kind: "session", session: s.name, x: ox, y: 0, z: oz, sx: PLATFORM, sy: 0.5, sz: PLATFORM });
    const slots = assign(prev.windows[s.name] ?? {}, s.windows.map((w) => w.id));
    windows[s.name] = slots;
    const pitch = (PLATFORM - 2 * PAD) / COLS;
    for (const w of s.windows) {
      const slot = slots[w.id] ?? 0;
      const tier = Math.floor(slot / TIER_SIZE);
      const inTier = slot % TIER_SIZE;
      const col = inTier % COLS;
      const row = Math.floor(inTier / COLS);
      const x = ox - PLATFORM / 2 + PAD + pitch * (col + 0.5);
      const z0 = oz - PLATFORM / 2 + PAD + pitch * (row + 0.5);
      boxes.push({
        key: windowKey(s.name, w.id), kind: "window", session: s.name, window: w.id, title: windowLabel(w),
        x: flat ? x + tier * 0.4 : x, y: flat ? 0.75 : 0.25 + 1.4 + tier * 2.2, z: flat ? z0 + tier * 0.4 : z0,
        sx: pitch * 0.82, sy: 1.1, sz: 0.35,
      });
    }
  }
  return { boxes, slots: { sessions, windows } };
}
