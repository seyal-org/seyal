// Post-build SEO and agent-surface verification over out/ (see scripts/seo-checks.mjs). Needs the build's SITE_URL and BASE_PATH.
// Usage: node scripts/check-seo.mjs [--dir out]
import { readFileSync } from 'node:fs';
import { parseEnv } from '../src/lib/env.ts';
import { checkSeo } from './seo-checks.mjs';
import { deriveDownloadState, parseReleases } from '../site/releases-schema.ts';

const i = process.argv.indexOf('--dir');
const dir = i > 0 ? process.argv[i + 1] : 'out';
const env = parseEnv(process.env, true);
const releases = parseReleases(JSON.parse(readFileSync(new URL('../site/generated/releases.json', import.meta.url), 'utf8')));
const publicRelease = deriveDownloadState(releases.releases) !== 'no-public-release';
const problems = checkSeo(dir, env, { publicRelease });
for (const p of problems) console.error(p);
console.log(`check-seo: ${problems.length} problem(s) in ${dir} (${env.siteUrl}${env.basePath})`);
process.exit(problems.length ? 1 : 0);
