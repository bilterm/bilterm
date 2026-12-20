import * as THREE from 'three';
import { CSS2DRenderer, CSS2DObject } from 'three/examples/jsm/renderers/CSS2DRenderer.js';
import { makeFixture } from './fixture.js';

const q = new URLSearchParams(location.search);
const S = +(q.get('s') || 8), W = +(q.get('w') || 12);
const data = makeFixture(S, W);
const spike = (window.__spike = { frames: 0, selected: null, nodes: [], renderer: null, webgl: false });

// ---- layout: deterministic grid of platforms, windows as cards on each platform
const cols = Math.ceil(Math.sqrt(S)), PW = 10, PG = 3;
const nodes = [];
data.forEach((s, i) => {
  const cx = (i % cols) * (PW + PG), cz = Math.floor(i / cols) * (PW + PG);
  nodes.push({ id: s.id, kind: 'session', x: cx, y: 0, z: cz, sx: PW, sy: 0.4, sz: PW, label: s.name });
  const wc = Math.ceil(Math.sqrt(W));
  s.windows.forEach((w, j) => {
    const x = cx - PW / 2 + 1.2 + (j % wc) * ((PW - 2) / wc), z = cz - PW / 2 + 1.2 + Math.floor(j / wc) * ((PW - 2) / wc);
    nodes.push({ id: w.id, kind: 'window', x, y: 0.9, z, sx: 1.4, sy: 1.0, sz: 0.2, label: w.title });
  });
});

// ---- DOM tree (primary interface)
const tree = document.getElementById('tree');
for (const s of data) {
  const li = document.createElement('li'); li.setAttribute('role', 'treeitem'); li.tabIndex = -1; li.textContent = s.name;
  tree.appendChild(li);
}

// ---- 3D scene (enhancement)
const cvs = document.getElementById('c');
const probe = document.createElement('canvas');
const gl = probe.getContext('webgl2');
spike.webgl = !!gl;
if (gl) {
  const ext = gl.getExtension('WEBGL_debug_renderer_info');
  spike.renderer = ext ? gl.getParameter(ext.UNMASKED_RENDERER_WEBGL) : gl.getParameter(gl.RENDERER);
}
if (!gl) { document.getElementById('status').textContent = 'no WebGL: tree only'; }
else {
  const W0 = innerWidth, H0 = innerHeight;
  const renderer = new THREE.WebGLRenderer({ canvas: cvs, antialias: false });
  renderer.setSize(W0, H0, false);
  const scene = new THREE.Scene(); scene.background = new THREE.Color(0x14161a);
  const cam = new THREE.PerspectiveCamera(40, W0 / H0, 0.1, 500);
  const span = cols * (PW + PG);
  cam.position.set(span / 2, span * 0.9, span * 1.1); cam.lookAt(span / 2 - PW, 0, span / 2 - PW);
  scene.add(new THREE.HemisphereLight(0xffffff, 0x333344, 1.6));
  const mk = (kind, color) => {
    const arr = nodes.filter(n => n.kind === kind);
    const m = new THREE.InstancedMesh(new THREE.BoxGeometry(1, 1, 1), new THREE.MeshLambertMaterial({ color }), arr.length);
    const d = new THREE.Object3D();
    arr.forEach((n, i) => { d.position.set(n.x, n.y, n.z); d.scale.set(n.sx, n.sy, n.sz); d.updateMatrix(); m.setMatrixAt(i, d.matrix); });
    m.userData.arr = arr; scene.add(m); return m;
  };
  const meshes = [mk('session', 0x3b6ea5), mk('window', 0xe0b040)];
  // CSS2D labels: sessions always, windows capped (budget ~60)
  const l2 = new CSS2DRenderer(); l2.setSize(W0, H0);
  Object.assign(l2.domElement.style, { position: 'absolute', top: 0, left: 0, pointerEvents: 'none' });
  document.getElementById('stage').appendChild(l2.domElement);
  let labels = 0;
  for (const n of nodes) {
    if (n.kind === 'window' && labels >= 60) continue;
    const el = document.createElement('div'); el.className = 'lbl'; el.textContent = n.label;
    const o = new CSS2DObject(el); o.position.set(n.x, n.y + 1, n.z); scene.add(o); labels++;
  }
  spike.labels = labels;

  let dirty = true;
  const draw = () => { dirty = false; renderer.render(scene, cam); l2.render(scene, cam); spike.frames++; };
  const mark = () => { if (!dirty) { dirty = true; requestAnimationFrame(draw); } };
  requestAnimationFrame(draw);
  spike.invalidate = mark;
  spike.orbit = (a) => { // continuous-motion hook for S2
    const c = new THREE.Vector3(span / 2 - PW, 0, span / 2 - PW), v = cam.position.clone().sub(c);
    v.applyAxisAngle(new THREE.Vector3(0, 1, 0), a); cam.position.copy(c.add(v)); cam.lookAt(c); mark();
  };
  spike.project = () => { // CSS px of every node centre, for S3
    scene.updateMatrixWorld(); cam.updateMatrixWorld();
    return nodes.map(n => { const p = new THREE.Vector3(n.x, n.y, n.z).project(cam);
      return { id: n.id, kind: n.kind, x: (p.x + 1) / 2 * W0, y: (1 - p.y) / 2 * H0 }; });
  };
  const ray = new THREE.Raycaster(), ndc = new THREE.Vector2();
  cvs.addEventListener('click', (e) => {
    ndc.set(e.offsetX / W0 * 2 - 1, -(e.offsetY / H0) * 2 + 1); ray.setFromCamera(ndc, cam);
    const hit = ray.intersectObjects(meshes, false)[0];
    spike.selected = hit ? hit.object.userData.arr[hit.instanceId].id : null;
    document.getElementById('status').textContent = 'selected ' + spike.selected;
  });
}
spike.nodes = nodes.length; spike.ready = true;
