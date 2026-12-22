// Runs after `next build`:
//   1. copies the docs images (website/public/images) into out/images (one copy of the images, in the repo)
//   2. writes the Markdown twins /raw/<path>.md from website/src/content/docs (same paths as the old site)
//   3. adds the per-page meta Content-Security-Policy (hashes of every inline script Next emitted), writes
//      the legacy redirect stubs, and writes the host files named by HOST_TARGET
//   3b. writes robots.txt, sitemap.xml, llms.txt, llms-full.txt, security.txt and the /raw/<page>.md twins (site/discovery-emit.ts)
//   4. builds the Pagefind search index over out/ (index and script load only when the palette searches)
// Usage: node scripts/postbuild.mjs   (build-time env: SITE_URL, BASE_PATH, HOST_TARGET)
import { spawnSync } from 'node:child_process';
import { cpSync, existsSync, mkdirSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { docsPages } from '../site/docs-content.ts';
import { emitDiscovery, rawCanonicals } from '../site/discovery-emit.ts';
import { emitSite } from '../site/emit.ts';
import { REDIRECTS } from '../site/policy.ts';
import { rawFile, rawTwin } from '../site/raw-twin.ts';
import { publicDir } from '../site/repo.ts';
import { connectOrigins, parseAnalyticsEnv } from '../site/analytics/config.ts';
import { parseEnv } from '../src/lib/env.ts';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const outDir = join(root, 'out');
if (!existsSync(join(outDir, 'index.html'))) throw new Error('out/index.html is missing: run `npm run build` first');
const env = parseEnv(process.env, true);

cpSync(join(publicDir(), 'images'), join(outDir, 'images'), { recursive: true });
const pages = docsPages();
for (const page of pages) {
  const file = join(outDir, rawFile(page.slug));
  mkdirSync(dirname(file), { recursive: true });
  writeFileSync(file, rawTwin(page, env.basePath));
}
console.log(`postbuild: ${pages.length} Markdown twins, docs images copied`);

const analytics = parseAnalyticsEnv(process.env, env.siteUrl, 'production');
const urls = { siteUrl: env.siteUrl, basePath: env.basePath };
// SOURCE_DATE_EPOCH fixes the build time (security.txt Expires) so the same commit builds the same files.
const epoch = process.env.SOURCE_DATE_EPOCH;
const found = emitDiscovery(outDir, urls, analytics, epoch ? new Date(Number(epoch) * 1000) : new Date());
console.log(`postbuild: ${found.files.length} discovery files and page twins (${found.rawPages} pages), llms-full.txt ${found.llmsFullBytes} bytes`);
const result = emitSite({
  outDir,
  deployDir: join(root, 'deploy'),
  siteUrl: env.siteUrl,
  basePath: env.basePath,
  hostTarget: env.hostTarget,
  redirects: REDIRECTS,
  connectSrc: connectOrigins(analytics),
  rawCanonicals: rawCanonicals(urls),
});
console.log(`postbuild: CSP on ${result.pages} pages, ${result.stubs} redirect stubs, analytics: ${analytics.provider}, host files: ${result.files.join(', ') || 'none (meta tags only)'}`);

const pagefind = spawnSync(join(root, 'node_modules', '.bin', 'pagefind'), ['--site', outDir, '--quiet'], { stdio: 'inherit', env: { ...process.env } });
if (pagefind.status !== 0) throw new Error('pagefind failed');
// The site's own palette is the interface; Pagefind's bundled UI files are never loaded.
for (const f of readdirSync(join(outDir, 'pagefind'))) if (/-ui\.(js|css)$|highlight\.js$/.test(f)) rmSync(join(outDir, 'pagefind', f));
console.log('postbuild: search index written to out/pagefind');
