// Deterministic fixture: n sessions x m windows (plus a stress variant).
export function makeFixture(sessions, windows) {
  const out = [];
  for (let s = 0; s < sessions; s++) {
    const wins = [];
    for (let w = 0; w < windows; w++) wins.push({ id: `s${s}w${w}`, title: `window ${w} of session ${s}` });
    out.push({ id: `s${s}`, name: `session-${String(s).padStart(2, '0')}`, windows: wins });
  }
  return out;
}
