import type { Graph } from "../src/model.ts";

export function graph(spec: Record<string, number[]>, active = Object.keys(spec)[0] ?? "", focused = -1): Graph {
  return {
    epoch: "e",
    activeSession: active,
    activeWindow: focused,
    sessions: Object.entries(spec).map(([name, ids]) => ({
      name, parent: null, active: name === active, live: true,
      windows: ids.map((id) => ({ id, title: `t${id}`, focused: name === active && id === focused })),
    })),
  };
}
