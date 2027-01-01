// Writes site/generated/releases.json from Git tags (run by the npm pre-scripts before build, test,
// typecheck, lint and dev). Deterministic: no timestamps. Fails when the state table and the Git tags
// disagree (see site/releases-build.ts); RELEASES_ALLOW_SHALLOW=1 tolerates missing tags for scratch builds.
// Usage: node scripts/make-releases.mjs [--out <file>]
import { execFileSync } from 'node:child_process';
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { buildReleasesData } from '../site/releases-build.ts';
import { publishedStateTable } from '../site/published-releases.ts';
import { RELEASE_TABLE } from '../site/release-states.ts';
import { PUBLIC_TAG_PATTERN } from '../site/releases-schema.ts';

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

let data;
try {
  const { SITE_RELEASE_TAG: targetTag, SITE_PUBLISHED_RELEASES: publicationFile } = process.env;
  if (targetTag && (!publicationFile || !PUBLIC_TAG_PATTERN.test(targetTag) ||
    git('merge-base', '--is-ancestor', `refs/tags/${targetTag}`, 'HEAD') === null)) {
    throw new Error('SITE_RELEASE_TAG must be reachable from HEAD and have GitHub publication data');
  }
  const allTags = (git('tag', '--list', 'v*') ?? '').split('\n').filter(Boolean);
  const merged = publicationFile ? git('tag', '--merged', 'HEAD', '--list', 'v*') : null;
  if (publicationFile && merged === null) throw new Error('cannot list the tags reachable from HEAD');
  const table = publicationFile
    ? publishedStateTable(JSON.parse(readFileSync(publicationFile, 'utf8')), new Set(merged.split('\n')), targetTag)
    : RELEASE_TABLE;
  const tags = targetTag ? allTags.filter((tag) => Object.hasOwn(table, tag)) : allTags;
  data = buildReleasesData({
    tags: () => tags,
    tagInfo(tag) {
      const out = git('log', '-1', '--format=%h %cs', '--abbrev=9', `refs/tags/${tag}^{commit}`);
      const m = /^([0-9a-f]{7,40}) (\d{4}-\d{2}-\d{2})$/.exec(out ?? '');
      return m ? { commit: m[1], date: m[2] } : null;
    },
    head: () => {
      const h = git('rev-parse', '--short=9', 'HEAD');
      return h && /^[0-9a-f]{7,40}$/.test(h) ? h : null;
    },
  }, table, {
    allowShallow: !publicationFile && process.env.RELEASES_ALLOW_SHALLOW === '1',
    allowUnlisted: !publicationFile && !process.env.CI,
    deployTag: targetTag,
  });
} catch (e) {
  console.error(`make-releases: ${e.message}`);
  process.exit(1);
}

mkdirSync(dirname(outFile), { recursive: true });
writeFileSync(outFile, `${JSON.stringify(data, null, 2)}\n`);
console.log(`releases: ${data.releases.length} tag(s), build ${data.buildCommit ?? 'unknown'} -> ${outFile}`);
