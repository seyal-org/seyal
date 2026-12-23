// Writes site/generated/releases.json from Git tags (run by the npm pre-scripts before build, test,
// typecheck, lint and dev). Deterministic: no timestamps. Fails when the state table and the Git tags
// disagree (see site/releases-build.ts); RELEASES_ALLOW_SHALLOW=1 tolerates missing tags for scratch builds.
// Usage: node scripts/make-releases.mjs [--out <file>]
import { execFileSync } from 'node:child_process';
import { mkdirSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { buildReleasesData } from '../site/releases-build.ts';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const outIdx = process.argv.indexOf('--out');
const outFile = outIdx > 0 ? process.argv[outIdx + 1] : join(root, 'site', 'generated', 'releases.json');

function git(...args) {
  try {
    return execFileSync('git', ['-C', root, ...args], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] }).trim();
  } catch {
    return null;
  }
}

const allowShallow = process.env.RELEASES_ALLOW_SHALLOW === '1';
let data;
try {
  data = buildReleasesData({
  tags: () => (git('tag', '--list', 'v*') ?? '').split('\n').filter(Boolean),
  tagInfo(tag) {
    const out = git('log', '-1', '--format=%h %cs', '--abbrev=9', `refs/tags/${tag}^{commit}`);
    const m = /^([0-9a-f]{7,40}) (\d{4}-\d{2}-\d{2})$/.exec(out ?? '');
    return m ? { commit: m[1], date: m[2] } : null;
  },
  head: () => {
    const h = git('rev-parse', '--short=9', 'HEAD');
    return h && /^[0-9a-f]{7,40}$/.test(h) ? h : null;
  },
  }, undefined, { allowShallow, allowUnlisted: !process.env.CI });
} catch (e) {
  console.error(`make-releases: ${e.message}`);
  process.exit(1);
}

mkdirSync(dirname(outFile), { recursive: true });
writeFileSync(outFile, `${JSON.stringify(data, null, 2)}\n`);
console.log(`releases: ${data.releases.length} tag(s), build ${data.buildCommit ?? 'unknown'} -> ${outFile}`);
