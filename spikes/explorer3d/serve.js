import { createServer } from 'node:http'; import { readFileSync } from 'node:fs';
const types = { '.html': 'text/html', '.js': 'text/javascript' };
createServer((req, res) => { const p = new URL(req.url, 'http://x').pathname; const f = p === '/' ? '/index.html' : p;
  try { const body = readFileSync('dist' + f); const ext = f.slice(f.lastIndexOf('.')); res.writeHead(200, { 'content-type': types[ext] || 'text/plain' }); res.end(body); }
  catch { res.writeHead(404); res.end(); } }).listen(+process.argv[2] || 8765, '127.0.0.1');
