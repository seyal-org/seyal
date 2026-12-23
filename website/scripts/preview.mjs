// Serve out/ on 127.0.0.1 for local review. Honors BASE_PATH (the prefix is stripped before lookup) and OUT_DIR (default out; e2e uses out-console and out-plausible).
import { createServer } from 'node:http';
import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { dirname, extname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const out = resolve(dirname(fileURLToPath(import.meta.url)), '..', process.env.OUT_DIR ?? 'out');
const base = process.env.BASE_PATH ?? '';
const port = Number(process.env.PORT ?? 8767);
const types = { '.html': 'text/html; charset=utf-8', '.js': 'text/javascript', '.css': 'text/css', '.json': 'application/json', '.txt': 'text/plain; charset=utf-8', '.svg': 'image/svg+xml', '.png': 'image/png', '.md': 'text/markdown; charset=utf-8', '.xml': 'application/atom+xml; charset=utf-8', '.wasm': 'application/wasm', '.webmanifest': 'application/manifest+json', '.pagefind': 'application/octet-stream' };

if (!existsSync(join(out, 'index.html'))) { console.error(`${out} is empty: run npm run build (or npm run e2e:variants) first`); process.exit(1); }

// Only files that exist in the output folder are ever read: it is indexed once, and a request is looked up in that index. A
// request path never reaches the file system, so there is nothing to traverse (a path outside the index is simply a 404).
const index = new Map();
const walk = (dir, prefix) => {
  for (const e of readdirSync(dir, { withFileTypes: true })) {
    const rel = `${prefix}/${e.name}`;
    if (e.isDirectory()) walk(join(dir, e.name), rel);
    else index.set(rel, join(dir, e.name));
  }
};
walk(out, '');
for (const key of [...index.keys()]) {
  if (key.endsWith('/index.html')) {
    const dir = key.slice(0, -'index.html'.length);
    index.set(dir, index.get(key));
    if (dir.length > 1) index.set(dir.slice(0, -1), index.get(key));
  }
}

createServer((req, res) => {
  let path = '/';
  try {
    path = decodeURIComponent((req.url ?? '/').split('?')[0] ?? '/');
  } catch {
    res.writeHead(400).end();
    return;
  }
  if (base && path.startsWith(base)) path = path.slice(base.length) || '/';
  let file = index.get(path);
  if (!file) { file = index.get('/404.html'); res.statusCode = 404; }
  res.setHeader('content-type', file.endsWith('sitemap.xml') ? 'application/xml; charset=utf-8' : (types[extname(file)] ?? 'application/octet-stream'));
  res.end(readFileSync(file));
}).listen(port, '127.0.0.1', () => console.log(`http://127.0.0.1:${port}${base}/`));
