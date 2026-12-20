// Accessible tree (WAI-ARIA tree pattern). The navigation and ARIA attributes are pure functions so
// they are tested without a DOM; `renderTree` only turns them into elements, via textContent.
import type { Graph } from "./model.ts";
import { matches, sessionKey, windowKey, windowLabel } from "./model.ts";

export interface Item {
  key: string;
  level: 1 | 2;
  label: string;
  /** Session rows only: how many windows it holds, and whether it is expanded. */
  count: number;
  expanded: boolean | null;
  current: boolean;
  live: boolean;
  parentKey: string | null;
  setSize: number;
  posInSet: number;
}

/** Glyphs shared with the drawer tree: a filled dot marks where you are, a hollow one a parked session. */
export const GLYPH_CURRENT = "\u25cf";
export const GLYPH_PARKED = "\u25cb";

/** Visible rows, in order, for the current filter and expansion state. A match in a window keeps its session. */
export function visibleItems(g: Graph, collapsed: ReadonlySet<string>, filter: string): Item[] {
  const rows: Item[] = [];
  const sess = g.sessions.filter((s) => matches(s.name, filter) || s.windows.some((w) => matches(windowLabel(w), filter)));
  sess.forEach((s, si) => {
    const key = sessionKey(s.name);
    const wins = matches(s.name, filter) ? s.windows : s.windows.filter((w) => matches(windowLabel(w), filter));
    const open = s.windows.length > 0 ? !collapsed.has(key) : null;
    rows.push({
      key, level: 1, label: s.name, count: s.windows.length, expanded: open,
      current: s.active && !s.windows.some((w) => w.focused), live: s.live,
      parentKey: null, setSize: sess.length, posInSet: si + 1,
    });
    if (open) {
      wins.forEach((w, wi) =>
        rows.push({
          key: windowKey(s.name, w.id), level: 2, label: windowLabel(w), count: 0, expanded: null,
          current: s.active && w.focused, live: s.live, parentKey: key, setSize: wins.length, posInSet: wi + 1,
        }),
      );
    }
  });
  return rows;
}

export function ariaAttrs(it: Item, tabbable: boolean): Record<string, string> {
  const a: Record<string, string> = {
    role: "treeitem",
    "aria-level": String(it.level),
    "aria-setsize": String(it.setSize),
    "aria-posinset": String(it.posInSet),
    tabindex: tabbable ? "0" : "-1",
  };
  if (it.expanded !== null) a["aria-expanded"] = String(it.expanded);
  if (it.current) a["aria-current"] = "true";
  return a;
}

/** Spoken/visible text: shape and glyph, never colour alone. */
export function itemText(it: Item): string {
  const glyph = it.current ? GLYPH_CURRENT : it.level === 1 && !it.live ? GLYPH_PARKED : " ";
  const extra = it.level === 1 ? ` (${it.count})` : "";
  const here = it.current ? " \u2014 current" : "";
  return `${glyph} ${it.label}${extra}${here}`;
}

export type Nav =
  | { type: "move"; key: string }
  | { type: "expand"; key: string }
  | { type: "collapse"; key: string }
  | { type: "activate"; key: string }
  | { type: "none" };

/** Key handling for the tree: Up/Down/Home/End move, Right expands or enters, Left collapses or leaves, Enter/Space activate. */
export function navigate(items: readonly Item[], currentKey: string | null, k: string): Nav {
  if (items.length === 0) return { type: "none" };
  const i = Math.max(0, items.findIndex((x) => x.key === currentKey));
  const cur = items[i] as Item;
  const move = (j: number): Nav => ({ type: "move", key: (items[Math.min(items.length - 1, Math.max(0, j))] as Item).key });
  switch (k) {
    case "ArrowDown": return move(i + 1);
    case "ArrowUp": return move(i - 1);
    case "Home": return move(0);
    case "End": return move(items.length - 1);
    case "ArrowRight":
      if (cur.expanded === false) return { type: "expand", key: cur.key };
      return cur.expanded === true ? move(i + 1) : { type: "none" };
    case "ArrowLeft":
      if (cur.expanded === true) return { type: "collapse", key: cur.key };
      return cur.parentKey !== null ? { type: "move", key: cur.parentKey } : { type: "none" };
    case "Enter":
    case " ":
      return { type: "activate", key: cur.key };
    default:
      return { type: "none" };
  }
}

export interface TreeHandlers {
  onActivate(key: string): void;
  onToggle(key: string): void;
  onMove(key: string): void;
}

/** Rebuilds the list. Everything is set through textContent/setAttribute; nothing is parsed as HTML. */
export function renderTree(root: HTMLElement, items: readonly Item[], focusKey: string | null, h: TreeHandlers): void {
  const had = root.contains(document.activeElement);
  root.textContent = "";
  const tabKey = items.some((x) => x.key === focusKey) ? focusKey : (items[0]?.key ?? null);
  for (const it of items) {
    const li = document.createElement("div");
    for (const [k, v] of Object.entries(ariaAttrs(it, it.key === tabKey))) li.setAttribute(k, v);
    li.dataset["key"] = it.key;
    li.className = `row l${it.level}${it.current ? " cur" : ""}${it.live ? "" : " parked"}`;
    li.textContent = itemText(it);
    li.addEventListener("click", () => {
      h.onMove(it.key);
      h.onActivate(it.key);
    });
    if (it.expanded !== null) {
      const t = document.createElement("button");
      t.type = "button";
      t.className = "twisty";
      t.tabIndex = -1;
      t.setAttribute("aria-label", `${it.expanded ? "Collapse" : "Expand"} ${it.label}`);
      t.textContent = it.expanded ? "\u25be" : "\u25b8";
      t.addEventListener("click", (e) => {
        e.stopPropagation();
        h.onToggle(it.key);
      });
      li.prepend(t);
    }
    root.appendChild(li);
  }
  if (had && tabKey !== null) {
    for (const el of Array.from(root.children) as HTMLElement[]) if (el.dataset["key"] === tabKey) el.focus();
  }
}
