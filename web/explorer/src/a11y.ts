// Live-region announcements and user preferences (reduced motion, forced colours). Preferences are
// read from the media queries only; nothing is stored, so nothing outlives the window.

export interface Prefs {
  reducedMotion: boolean;
  forcedColors: boolean;
  dark: boolean;
}

export function readPrefs(mm: (q: string) => { matches: boolean } = (q) => matchMedia(q)): Prefs {
  return {
    reducedMotion: mm("(prefers-reduced-motion: reduce)").matches,
    forcedColors: mm("(forced-colors: active)").matches,
    dark: mm("(prefers-color-scheme: dark)").matches,
  };
}

/** Announce a message politely, and not twice in a row (a repeat would be read out again). */
export function makeAnnouncer(el: HTMLElement): (msg: string) => void {
  let last = "";
  return (msg) => {
    if (msg === last) return;
    last = msg;
    el.textContent = msg;
  };
}

export const HELP_LINES: readonly string[] = [
  "Tab: into the tree and out of it",
  "Up / Down / Home / End: move",
  "Right / Left: expand, collapse, or go to the parent",
  "Enter or Space, or a click: focus that session or window in bilterm",
  "/: filter by name, Escape: clear the filter",
  "3D view: + and - zoom, Shift+arrows orbit, 0 resets, F flat or tiered",
  "?: this help",
];
