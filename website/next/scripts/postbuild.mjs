// Runs after `next build`: adds the per-page meta Content-Security-Policy (hashes of every inline script
// Next emitted), writes redirect stubs, and writes the host files named by HOST_TARGET.
// Usage: node scripts/postbuild.mjs   (build-time env: SITE_URL, BASE_PATH, HOST_TARGET)
import { existsSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { emitSite } from '../site/emit.ts';
import { REDIRECTS } from '../site/policy.ts';
import { parseEnv } from '../src/lib/env.ts';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const outDir = join(root, 'out');
if (!existsSync(join(outDir, 'index.html'))) throw new Error('out/index.html is missing: run `npm run build` first');
const env = parseEnv(process.env, true);
const result = emitSite({
  outDir,
  deployDir: join(root, 'deploy'),
  siteUrl: env.siteUrl,
  basePath: env.basePath,
  hostTarget: env.hostTarget,
  redirects: REDIRECTS,
});
console.log(`postbuild: CSP on ${result.pages} pages, ${result.stubs} redirect stubs, host files: ${result.files.join(', ') || 'none (meta tags only)'}`);
