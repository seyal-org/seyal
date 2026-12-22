// Serve out/ on 127.0.0.1 for local review. Honors BASE_PATH (the prefix is stripped before lookup) and OUT_DIR (default out; e2e uses out-console and out-plausible).
import { createServer } from 'node:http';
import { existsSync, readFileSync, statSync } from 'node:fs';
import { dirname, extname, isAbsolute, join, normalize, relative } from 'node:path';
import { fileURLToPath } from 'node:url';

const out = join(dirname(fileURLToPath(import.meta.url)), '..', process.env.OUT_DIR ?? 'out');
const base = process.env.BASE_PATH ?? '';
const port = Number(process.env.PORT ?? 8767);
const types = { '.html': 'text/html; charset=utf-8', '.js': 'text/javascript', '.css': 'text/css', '.json': 'application/json', '.txt': 'text/plain; charset=utf-8', '.svg': 'image/svg+xml', '.png': 'image/png', '.md': 'text/markdown; charset=utf-8', '.xml': 'application/atom+xml; charset=utf-8', '.wasm': 'application/wasm', '.webmanifest': 'application/manifest+json', '.pagefind': 'application/octet-stream' };

if (!existsSync(join(out, 'index.html'))) { console.error(`${out} is empty: run npm run build (or npm run e2e:variants) first`); process.exit(1); }

createServer((req, res) => {
  let path = decodeURIComponent((req.url ?? '/').split('?')[0] ?? '/');
  if (base && path.startsWith(base)) path = path.slice(base.length) || '/';
  let file = normalize(join(out, path));
  // Containment by relative path, not a string prefix (`out-console` starts with `out`) and separator-safe.
  const rel = relative(out, file);
  if (rel.startsWith('..') || isAbsolute(rel)) { res.writeHead(403).end(); return; }
  if (existsSync(file) && statSync(file).isDirectory()) file = join(file, 'index.html');
  if (!existsSync(file)) { file = join(out, '404.html'); res.statusCode = 404; }
  res.setHeader('content-type', file.endsWith('sitemap.xml') ? 'application/xml; charset=utf-8' : (types[extname(file)] ?? 'application/octet-stream'));
  res.end(readFileSync(file));
}).listen(port, '127.0.0.1', () => console.log(`http://127.0.0.1:${port}${base}/`));
