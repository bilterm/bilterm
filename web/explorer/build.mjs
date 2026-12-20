// Builds web/explorer/src into src/api/explorer_assets (what the Rust binary embeds with include_bytes!).
//   node build.mjs           write the three assets
//   node build.mjs --check   rebuild in memory and fail if the committed assets differ or exceed the budget
import { build } from "esbuild";
import { createHash } from "node:crypto";
import { readFileSync, writeFileSync, existsSync } from "node:fs";
import { brotliCompressSync } from "node:zlib";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const out = join(here, "..", "..", "src", "api", "explorer_assets");
// Size budget for the minified bundle. three.js's WebGLRenderer alone is ~540 KB (spike S5), so the
// owner decision recorded in docs/plans/milestone-3d-explorer.md raises the budget to 600 KB.
const BUDGET_MIN_BYTES = 600 * 1024;
const BUDGET_BROTLI_BYTES = 160 * 1024;

const r = await build({
  entryPoints: [join(here, "src", "main.ts")],
  bundle: true, minify: true, format: "iife", target: "es2022", platform: "browser",
  write: false, legalComments: "none", outfile: "explorer.js", logLevel: "warning",
});
const THIRD_PARTY = "/* three.js r187, MIT License, Copyright 2010-2025 three.js authors. https://github.com/mrdoob/three.js/blob/dev/LICENSE */\n";
const js = THIRD_PARTY + (r.outputFiles[0]?.text ?? "");
const css = readFileSync(join(here, "src", "explorer.css"), "utf8");
const html = readFileSync(join(here, "src", "index.html"), "utf8");
const files = { "explorer.js": js, "explorer.css": css, "index.html": html };
const sha = (s) => createHash("sha256").update(s).digest("hex").slice(0, 16);
const min = Buffer.byteLength(js);
const br = brotliCompressSync(Buffer.from(js)).length;
const report = { minBytes: min, brotliBytes: br, sha: sha(js + css + html) };

let bad = [];
if (min > BUDGET_MIN_BYTES) bad.push(`minified ${min} > budget ${BUDGET_MIN_BYTES}`);
if (br > BUDGET_BROTLI_BYTES) bad.push(`brotli ${br} > budget ${BUDGET_BROTLI_BYTES}`);
if (process.argv.includes("--check")) {
  for (const [name, text] of Object.entries(files)) {
    const p = join(out, name);
    if (!existsSync(p) || readFileSync(p, "utf8") !== text) bad.push(`drift: src/api/explorer_assets/${name} differs from a fresh build (run: cd web/explorer && npm run build)`);
  }
} else {
  for (const [name, text] of Object.entries(files)) writeFileSync(join(out, name), text);
}
console.log(JSON.stringify(report));
if (bad.length) { console.error(bad.join("\n")); process.exit(1); }
