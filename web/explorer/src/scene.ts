// The 3D enhancement. three.js is used for instanced boxes, one outline, and a few text sprites; the
// accessible tree is the primary interface, so everything here is optional and renders on demand.
import {
  BoxGeometry, BufferAttribute, CanvasTexture, Color, EdgesGeometry, Group, InstancedMesh, LineBasicMaterial,
  LineSegments, MathUtils, MeshLambertMaterial, Object3D, PerspectiveCamera, Raycaster, Scene, Sprite,
  SpriteMaterial, Vector2, WebGLRenderer, HemisphereLight, DirectionalLight,
} from "three";
import type { Box } from "./layout.ts";
import type { Palette } from "./theme.ts";
import { GLYPH_CURRENT } from "./tree.ts";

const MAX_LABELS = 60;

export function webglAvailable(doc: Document = document): boolean {
  try {
    return doc.createElement("canvas").getContext("webgl2") !== null;
  } catch {
    return false;
  }
}

export interface SceneHandlers {
  onPick(key: string): void;
}

export interface View {
  update(boxes: readonly Box[], current: string | null, parked: ReadonlySet<string>): void;
  setPalette(p: Palette): void;
  zoom(f: number): void;
  orbit(dyaw: number, dpitch: number): void;
  reset(): void;
  setFlat(flat: boolean): void;
  resize(): void;
  dispose(): void;
}

interface Cam { yaw: number; pitch: number; dist: number; tx: number; tz: number }

export function createScene(canvas: HTMLCanvasElement, h: SceneHandlers, pal: Palette): View {
  const renderer = new WebGLRenderer({ canvas, antialias: false, powerPreference: "low-power" });
  renderer.setPixelRatio(Math.min(devicePixelRatio || 1, 2));
  const scene = new Scene();
  const camera = new PerspectiveCamera(40, 1, 0.1, 1000);
  scene.add(new HemisphereLight(0xffffff, 0x445566, 1.7));
  const sun = new DirectionalLight(0xffffff, 0.8);
  sun.position.set(0.5, 1, 0.3);
  scene.add(sun);
  const root = new Group();
  scene.add(root);
  const ray = new Raycaster();
  let palette = pal;
  let flat = false;
  let boxes: readonly Box[] = [];
  let current: string | null = null;
  let parked: ReadonlySet<string> = new Set();
  let cam: Cam = { yaw: 0.6, pitch: 0.75, dist: 40, tx: 0, tz: 0 };
  let dirty = true;
  let raf = 0;
  const meshes: InstancedMesh[] = [];
  const keysByMesh = new Map<InstancedMesh, string[]>();
  const geo = new BoxGeometry(1, 1, 1);
  const edges = new EdgesGeometry(geo);

  const apply = () => {
    const pitch = flat ? Math.PI / 2 - 0.001 : cam.pitch;
    const d = cam.dist;
    camera.position.set(cam.tx + d * Math.cos(pitch) * Math.sin(cam.yaw), d * Math.sin(pitch), cam.tz + d * Math.cos(pitch) * Math.cos(cam.yaw));
    camera.lookAt(cam.tx, 0, cam.tz);
    camera.updateMatrixWorld();
  };
  const render = () => {
    raf = 0;
    if (!dirty) return;
    dirty = false;
    apply();
    renderer.render(scene, camera);
  };
  const want = () => {
    dirty = true;
    if (!raf) raf = requestAnimationFrame(render);
  };

  const clear = () => {
    for (const c of [...root.children]) {
      root.remove(c);
      const m = c as Partial<InstancedMesh & Sprite & LineSegments>;
      if (m.material) {
        const mat = m.material as MeshLambertMaterial | SpriteMaterial | LineBasicMaterial;
        if ("map" in mat && mat.map) mat.map.dispose();
        mat.dispose();
      }
      if (c instanceof InstancedMesh) c.dispose();
    }
    meshes.length = 0;
    keysByMesh.clear();
  };

  const label = (text: string, color: string, bg: string, x: number, y: number, z: number, scale: number): Sprite => {
    const c = document.createElement("canvas");
    c.width = 256;
    c.height = 64;
    const g = c.getContext("2d");
    if (g) {
      const shown = text.length > 40 ? `${text.slice(0, 39)}\u2026` : text;
      let px = text.length === 1 ? 60 : 34;
      g.font = `bold ${px}px system-ui, sans-serif`;
      // Shrink long titles to fit the 256 px texture (floor 20 px); fillText maxWidth squeezes the rest.
      while (px > 20 && g.measureText(shown).width > 236) {
        px -= 2;
        g.font = `bold ${px}px system-ui, sans-serif`;
      }
      g.textAlign = "center";
      g.textBaseline = "middle";
      g.lineWidth = 6;
      g.strokeStyle = bg;
      g.strokeText(shown, 128, 32, 240);
      g.fillStyle = color;
      g.fillText(shown, 128, 32, 240);
    }
    const s = new Sprite(new SpriteMaterial({ map: new CanvasTexture(c), depthTest: false, transparent: true }));
    s.position.set(x, y, z);
    s.scale.set(scale, scale / 4, 1);
    s.renderOrder = 10;
    return s;
  };

  const rebuild = () => {
    clear();
    (scene.background as Color | null) = new Color(palette.background);
    const groups: Array<["session" | "window", Box[]]> = [["session", boxes.filter((b) => b.kind === "session")], ["window", boxes.filter((b) => b.kind === "window")]];
    const d = new Object3D();
    const col = new Color();
    for (const [kind, arr] of groups) {
      if (arr.length === 0) continue;
      const m = new InstancedMesh(geo, new MeshLambertMaterial(), arr.length);
      arr.forEach((b, i) => {
        d.position.set(b.x, b.y, b.z);
        d.scale.set(b.sx, b.sy, b.sz);
        d.updateMatrix();
        m.setMatrixAt(i, d.matrix);
        const here = b.key === current;
        const dim = kind === "session" ? parked.has(b.session) : parked.has(b.session);
        m.setColorAt(i, col.set(here ? palette.current : kind === "session" ? (dim ? palette.parked : palette.session) : dim ? palette.parked : palette.window));
      });
      m.instanceMatrix.needsUpdate = true;
      if (m.instanceColor) (m.instanceColor as BufferAttribute).needsUpdate = true;
      m.computeBoundingSphere();
      root.add(m);
      meshes.push(m);
      keysByMesh.set(m, arr.map((b) => b.key));
    }
    const cur = boxes.find((b) => b.key === current);
    if (cur) {
      const o = new LineSegments(edges, new LineBasicMaterial({ color: palette.outline, depthTest: false }));
      o.position.set(cur.x, cur.y, cur.z);
      o.scale.set(cur.sx * 1.12, cur.sy * 1.8 + (cur.kind === "session" ? 0.3 : 0), cur.sz * 1.12);
      o.renderOrder = 9;
      root.add(o);
      root.add(label(GLYPH_CURRENT, palette.label, palette.labelBg, cur.x, cur.y + (cur.kind === "session" ? 2.6 : 2.4), cur.z, 6));
      if (cur.kind === "window" && cur.title) root.add(label(cur.title, palette.label, palette.labelBg, cur.x, cur.y + 3.6, cur.z, 7));
    }
    boxes.filter((b) => b.kind === "session").slice(0, MAX_LABELS).forEach((b) => root.add(label(b.session, palette.label, palette.labelBg, b.x, 1.6, b.z + b.sz / 2 + 1.2, 7)));
    want();
  };

  const fit = () => {
    if (boxes.length === 0) return;
    let x0 = Infinity, x1 = -Infinity, z0 = Infinity, z1 = -Infinity;
    for (const b of boxes) {
      x0 = Math.min(x0, b.x - b.sx / 2); x1 = Math.max(x1, b.x + b.sx / 2);
      z0 = Math.min(z0, b.z - b.sz / 2); z1 = Math.max(z1, b.z + b.sz / 2);
    }
    cam = { ...cam, tx: (x0 + x1) / 2, tz: (z0 + z1) / 2, dist: Math.max(34, (Math.max(x1 - x0, z1 - z0) * 2.1) / Math.min(1, camera.aspect)) };
  };

  const size = () => {
    const w = Math.max(1, canvas.clientWidth), hh = Math.max(1, canvas.clientHeight);
    renderer.setSize(w, hh, false);
    camera.aspect = w / hh;
    camera.updateProjectionMatrix();
    want();
  };

  const pick = (cx: number, cy: number): string | null => {
    const r = canvas.getBoundingClientRect();
    ray.setFromCamera(new Vector2(((cx - r.left) / r.width) * 2 - 1, -(((cy - r.top) / r.height) * 2 - 1)), camera);
    apply();
    camera.updateMatrixWorld();
    let best: { d: number; key: string } | null = null;
    for (const m of meshes) {
      const hit = ray.intersectObject(m, false)[0];
      const keys = keysByMesh.get(m);
      if (hit && hit.instanceId !== undefined && keys && (!best || hit.distance < best.d)) best = { d: hit.distance, key: keys[hit.instanceId] as string };
    }
    return best ? (best as { key: string }).key : null;
  };

  let down: { x: number; y: number; moved: boolean } | null = null;
  const onDown = (e: PointerEvent) => { down = { x: e.clientX, y: e.clientY, moved: false }; canvas.setPointerCapture(e.pointerId); };
  const onMove = (e: PointerEvent) => {
    if (!down) return;
    const dx = e.clientX - down.x, dy = e.clientY - down.y;
    if (Math.abs(dx) + Math.abs(dy) > 4) down.moved = true;
    if (down.moved) { view.orbit(dx * 0.006, dy * 0.006); down.x = e.clientX; down.y = e.clientY; }
  };
  const onUp = (e: PointerEvent) => {
    const was = down;
    down = null;
    if (was && !was.moved) {
      const k = pick(e.clientX, e.clientY);
      if (k) h.onPick(k);
    }
  };
  const onWheel = (e: WheelEvent) => { e.preventDefault(); view.zoom(e.deltaY > 0 ? 1.1 : 1 / 1.1); };
  canvas.addEventListener("pointerdown", onDown);
  canvas.addEventListener("pointermove", onMove);
  canvas.addEventListener("pointerup", onUp);
  canvas.addEventListener("wheel", onWheel, { passive: false });
  const ro = new ResizeObserver(size);
  ro.observe(canvas);

  let first = true;
  const view: View = {
    update(b, cur, park) {
      boxes = b; current = cur; parked = park;
      if (first && b.length > 0) { fit(); first = false; }
      rebuild();
    },
    setPalette(p) { palette = p; rebuild(); },
    zoom(f) { cam = { ...cam, dist: MathUtils.clamp(cam.dist * f, 6, 400) }; want(); },
    orbit(dyaw, dpitch) { cam = { ...cam, yaw: cam.yaw - dyaw, pitch: MathUtils.clamp(cam.pitch + dpitch, 0.15, 1.45) }; want(); },
    reset() { cam = { ...cam, yaw: 0.6, pitch: 0.75 }; fit(); want(); },
    setFlat(f) { flat = f; want(); },
    resize: size,
    dispose() {
      ro.disconnect();
      if (raf) cancelAnimationFrame(raf);
      canvas.removeEventListener("pointerdown", onDown);
      canvas.removeEventListener("pointermove", onMove);
      canvas.removeEventListener("pointerup", onUp);
      canvas.removeEventListener("wheel", onWheel);
      clear();
      geo.dispose();
      edges.dispose();
      renderer.dispose();
    },
  };
  size();
  return view;
}
