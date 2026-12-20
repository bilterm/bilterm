// Wires the pieces: connect, poll, render the tree (always) and the 3D scene (when WebGL exists).
import { HELP_LINES, makeAnnouncer, readPrefs } from "./a11y.ts";
import { ApiError, connect, nextDelay } from "./api.ts";
import type { Api } from "./api.ts";
import { emptySlots, layout } from "./layout.ts";
import type { Slots } from "./layout.ts";
import type { Graph } from "./model.ts";
import { currentKey, diffGraphs, targetOf } from "./model.ts";
import { createScene, webglAvailable } from "./scene.ts";
import type { View } from "./scene.ts";
import { palette } from "./theme.ts";
import { navigate, renderTree, visibleItems } from "./tree.ts";

const $ = <T extends HTMLElement>(id: string): T => document.getElementById(id) as T;

function start(): void {
  const status = $("status");
  const live = $("live");
  const treeEl = $("tree");
  const canvas = $<HTMLCanvasElement>("scene");
  const filterEl = $<HTMLInputElement>("filter");
  const help = $("help");
  const empty = $("empty");
  const announce = makeAnnouncer(live);
  const prefs = readPrefs();
  const collapsed = new Set<string>();
  let graph: Graph | null = null;
  let slots: Slots = emptySlots();
  let flat = false;
  let focusKey: string | null = null;
  let api: Api | null = null;
  let view: View | null = null;
  let filter = "";

  // Text for the reader of a page that cannot show 3D.
  if (webglAvailable()) {
    view = createScene(canvas, { onPick: (k) => { focusKey = k; void activate(k); } }, palette(prefs));
  } else {
    canvas.hidden = true;
    $("stage").classList.add("no3d");
    $("note3d").textContent = "3D view unavailable here (no WebGL). The tree has everything.";
  }

  const redraw = (): void => {
    if (!graph) return;
    const items = visibleItems(graph, collapsed, filter);
    if (focusKey === null || !items.some((i) => i.key === focusKey)) focusKey = currentKey(graph) ?? items[0]?.key ?? null;
    renderTree(treeEl, items, focusKey, {
      onActivate: (k) => void activate(k),
      onToggle: (k) => { if (!collapsed.delete(k)) collapsed.add(k); redraw(); },
      onMove: (k) => { focusKey = k; },
    });
    empty.hidden = graph.sessions.length > 0;
    if (view) {
      const r = layout(graph, slots, flat);
      slots = r.slots;
      view.update(r.boxes, currentKey(graph), new Set(graph.sessions.filter((s) => !s.live).map((s) => s.name)));
    }
  };

  const apply = (g: Graph): void => {
    const d = diffGraphs(graph, g);
    graph = g;
    redraw();
    status.textContent = `${g.sessions.length} ${g.sessions.length === 1 ? "session" : "sessions"}`;
    if (d.added.length + d.removed.length > 0 && d.added.length + d.removed.length < 10) {
      announce(`${d.added.length} added, ${d.removed.length} removed`);
    }
  };

  const activate = async (key: string): Promise<void> => {
    const t = targetOf(key);
    if (!t || !api) return;
    try {
      await api.focus(t); // optimistic: the next poll reconciles
      announce(`Focused ${t.window === undefined ? t.session : `window ${t.window} in ${t.session}`}`);
      await poll();
    } catch (e) {
      status.textContent = e instanceof Error ? e.message : "focus failed";
      announce(status.textContent);
    }
  };

  let failures = 0;
  let timer = 0;
  const poll = async (): Promise<void> => {
    if (!api) return;
    clearTimeout(timer);
    try {
      const g = await api.graph();
      failures = 0;
      if (g) apply(g);
    } catch (e) {
      failures++;
      status.textContent = e instanceof Error ? e.message : "update failed";
      announce(status.textContent);
      if (e instanceof ApiError && e.fatal) return;
    }
    timer = window.setTimeout(() => void poll(), nextDelay(failures));
  };

  treeEl.addEventListener("keydown", (e) => {
    if (!graph) return;
    const items = visibleItems(graph, collapsed, filter);
    const n = navigate(items, focusKey, e.key);
    if (n.type === "none") return;
    e.preventDefault();
    if (n.type === "move") { focusKey = n.key; redraw(); }
    else if (n.type === "expand") { collapsed.delete(n.key); redraw(); }
    else if (n.type === "collapse") { collapsed.add(n.key); redraw(); }
    else void activate(n.key);
  });

  filterEl.addEventListener("input", () => { filter = filterEl.value; redraw(); });
  filterEl.addEventListener("keydown", (e) => {
    if (e.key === "Escape") { filterEl.value = ""; filter = ""; redraw(); treeEl.querySelector<HTMLElement>("[tabindex='0']")?.focus(); }
  });

  const showHelp = (on: boolean): void => { help.hidden = !on; if (on) $("help-close").focus(); };
  $("help-list").replaceChildren(...HELP_LINES.map((l) => Object.assign(document.createElement("li"), { textContent: l })));
  $("help-close").addEventListener("click", () => showHelp(false));
  $("help-open").addEventListener("click", () => showHelp(true));

  document.addEventListener("keydown", (e) => {
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    const typing = document.activeElement === filterEl;
    if (e.key === "Escape" && !help.hidden) { showHelp(false); return; }
    if (typing) return;
    switch (e.key) {
      case "/": e.preventDefault(); filterEl.focus(); break;
      case "?": showHelp(help.hidden); break;
      case "+": case "=": view?.zoom(1 / 1.2); break;
      case "-": view?.zoom(1.2); break;
      case "0": view?.reset(); break;
      case "f": case "F": flat = !flat; view?.setFlat(flat); redraw(); announce(flat ? "Flat view" : "Tiered view"); break;
      case "ArrowLeft": case "ArrowRight": case "ArrowUp": case "ArrowDown":
        if (e.shiftKey && view) {
          e.preventDefault();
          view.orbit(e.key === "ArrowLeft" ? -0.15 : e.key === "ArrowRight" ? 0.15 : 0, e.key === "ArrowUp" ? -0.1 : e.key === "ArrowDown" ? 0.1 : 0);
        }
        break;
      default:
    }
  });

  // Follow the system theme and forced-colours changes.
  for (const q of ["(prefers-color-scheme: dark)", "(forced-colors: active)"]) {
    matchMedia(q).addEventListener("change", () => view?.setPalette(palette(readPrefs())));
  }

  const params = new URLSearchParams(location.search);
  const nonce = params.get("n");
  history.replaceState(null, "", location.pathname); // drop the one-time code from the address bar
  status.textContent = "Connecting\u2026";
  connect(nonce, (u, init) => fetch(u, init)).then(
    (a) => { api = a; void poll(); },
    (e) => { status.textContent = e instanceof Error ? e.message : "not connected"; announce(status.textContent); },
  );
}

start();
