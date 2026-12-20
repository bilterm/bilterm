// Colours for the 3D scene. Meaning is never carried by colour alone (shape, outline and glyph carry
// it too), so these only need to stay readable: dark, light, and forced-colours (system colours).
import type { Prefs } from "./a11y.ts";

export interface Palette {
  background: number;
  session: number;
  parked: number;
  window: number;
  current: number;
  outline: number;
  label: string;
  labelBg: string;
}

export function palette(p: Prefs): Palette {
  if (p.forcedColors) {
    return { background: 0x000000, session: 0x808080, parked: 0x404040, window: 0xc0c0c0, current: 0xffff00, outline: 0xffffff, label: "#ffffff", labelBg: "#000000" };
  }
  return p.dark
    ? { background: 0x14161a, session: 0x3b6ea5, parked: 0x2c3a4d, window: 0x9aa7b8, current: 0xf2c14e, outline: 0xffffff, label: "#e8ecf1", labelBg: "#14161a" }
    : { background: 0xf4f5f7, session: 0x4a7fb8, parked: 0xaebccd, window: 0x6b7686, current: 0xc77700, outline: 0x000000, label: "#14161a", labelBg: "#f4f5f7" };
}
