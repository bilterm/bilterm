import { build } from 'esbuild'; import { brotliCompressSync } from 'node:zlib'; import { readFileSync, copyFileSync, mkdirSync } from 'node:fs';
mkdirSync('dist', { recursive: true });
await build({ entryPoints: ['src/app.js'], bundle: true, minify: true, format: 'esm', outfile: 'dist/app.js', legalComments: 'none' });
copyFileSync('src/index.html', 'dist/index.html');
const b = readFileSync('dist/app.js');
console.log(JSON.stringify({ minBytes: b.length, brotliBytes: brotliCompressSync(b).length }));
