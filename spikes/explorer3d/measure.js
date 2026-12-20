import { spawn } from 'node:child_process';
import { mkdtempSync } from 'node:fs'; import { tmpdir } from 'node:os';
const sleep = ms => new Promise(r => setTimeout(r, ms));
async function run(flags, url, fn) {
  const port = 9300 + Math.floor(Math.random() * 500);
  const ch = spawn('/usr/bin/google-chrome', ['--headless=new', `--remote-debugging-port=${port}`, `--user-data-dir=${mkdtempSync(tmpdir() + '/x3-')}`,
    '--no-first-run', '--window-size=1280,720', ...flags, 'about:blank'], { stdio: 'ignore' });
  try {
    let tabs; for (let i = 0; i < 50; i++) { try { tabs = await (await fetch(`http://127.0.0.1:${port}/json`)).json(); if (tabs.find(t => t.type === 'page')) break; } catch {} await sleep(200); }
    const ws = new WebSocket(tabs.find(t => t.type === 'page').webSocketDebuggerUrl); await new Promise(r => ws.onopen = r);
    let id = 0; const pend = new Map(); ws.onmessage = e => { const m = JSON.parse(e.data); if (m.id && pend.has(m.id)) pend.get(m.id)(m); };
    const send = (method, params = {}) => new Promise(r => { const i = ++id; pend.set(i, r); ws.send(JSON.stringify({ id: i, method, params })); });
    const ev = async expr => (await send('Runtime.evaluate', { expression: expr, returnByValue: true, awaitPromise: true })).result?.result?.value;
    await send('Emulation.setDeviceMetricsOverride', { width: 1280, height: 720, deviceScaleFactor: 1, mobile: false });
    await send('Page.navigate', { url });
    for (let i = 0; i < 100 && !(await ev('!!(window.__spike&&window.__spike.ready)')); i++) await sleep(200);
    return await fn({ send, ev });
  } finally { ch.kill(); }
}
const base = 'http://127.0.0.1:8765/';
const SW = ['--enable-unsafe-swiftshader'];
const out = {};
// S1
for (const [name, flags] of [['default', []], ['swiftshader', SW]])
  out['S1_' + name] = await run(flags, base, ({ ev }) => ev('JSON.stringify({webgl:__spike.webgl,renderer:__spike.renderer,nodes:__spike.nodes,labels:__spike.labels})'));
// S2 (page render frames; 200 nodes ~ 8x12=104 nodes + 8 sessions; also 16x12=208)
for (const [s, w] of [[8, 12], [16, 12]]) {
  out[`S2_${s}x${w}`] = await run(SW, `${base}?s=${s}&w=${w}`, async ({ ev }) => {
    const n = await ev('__spike.nodes'); const f0 = await ev('__spike.frames'); const t0 = Date.now();
    await ev(`new Promise(r=>{let k=0;const t=()=>{__spike.orbit(0.01);if(++k<300)setTimeout(t,0);else r(1)};t()})`);
    const moveFps = ((await ev('__spike.frames')) - f0) / ((Date.now() - t0) / 1000);
    await sleep(500); const i0 = await ev('__spike.frames'); await sleep(10000); const idle = (await ev('__spike.frames')) - i0;
    return { nodes: n, moveFps: +moveFps.toFixed(1), idleFramesIn10s: idle };
  });
}
// S3
out.S3 = await run(SW, base, async ({ send, ev }) => {
  const pts = JSON.parse(await ev('JSON.stringify(__spike.project())')).filter(p => p.x > 0 && p.x < 1280 && p.y > 0 && p.y < 720);
  let seed = 7; const rnd = () => (seed = (seed * 1103515245 + 12345) % 2147483648) / 2147483648;
  let ok = 0, wrong = [], t = 0;
  const pick = [...Array(100)].map(() => pts[Math.floor(rnd() * pts.length)]);
  for (const p of pick) {
    await ev('__spike.selected=null');
    for (const type of ['mousePressed', 'mouseReleased']) await send('Input.dispatchMouseEvent', { type, x: p.x, y: p.y, button: 'left', clickCount: 1 });
    await sleep(15); const sel = await ev('__spike.selected');
    if (sel === p.id) ok++; else wrong.push(`${p.id}->${sel}`);
  }
  return { onScreen: pts.length, correct: ok, of: 100, wrongSample: wrong.slice(0, 8), wrongKinds: { sessionTargets: pick.filter(p => p.kind === 'session').length } };
});
console.log(JSON.stringify(out, null, 1));
