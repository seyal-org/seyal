// Launch gate: a production build for a real domain must not ship transliterations nobody native has reviewed.
// Run by `prebuild`. It fails when SITE_URL is a production host (anything except localhost, example.org and the
// preview or interim hosts below) and any entry of site/langs.ts has reviewed:false.
// Override on purpose with ALLOW_UNREVIEWED_LANGS=1 (the override is printed, so it shows in the build log).
// Usage: node scripts/launch-gate.mjs            (reads SITE_URL and ALLOW_UNREVIEWED_LANGS from the environment)
import { fileURLToPath } from 'node:url';
import { LANGS } from '../site/langs.ts';

const NON_PRODUCTION = [/^localhost$/, /^127\./, /^\[?::1\]?$/, /(^|\.)example\.(org|com|net)$/, /\.github\.io$/, /\.pages\.dev$/, /\.vercel\.app$/, /\.netlify\.app$/];

/** True when the origin is a host the launch gate protects. An unset or unparsable SITE_URL is not production here (the env schema rejects it). */
export function isProductionHost(siteUrl) {
  if (!siteUrl) return false;
  let host;
  try {
    host = new URL(siteUrl).hostname;
  } catch {
    return false;
  }
  return !NON_PRODUCTION.some((re) => re.test(host));
}

/** Returns { ok, message }. */
export function checkLaunchGate(env, langs = LANGS) {
  const unreviewed = langs.filter((e) => !e.reviewed).map((e) => e.code);
  if (!isProductionHost(env.SITE_URL)) return { ok: true, message: `launch gate: ${env.SITE_URL ?? 'no SITE_URL'} is not a production host, skipped` };
  if (unreviewed.length === 0) return { ok: true, message: 'launch gate: all language entries are native-reviewed' };
  if (env.ALLOW_UNREVIEWED_LANGS === '1') {
    return { ok: true, message: `launch gate: OVERRIDDEN by ALLOW_UNREVIEWED_LANGS=1, ${unreviewed.length} unreviewed entries ship` };
  }
  return {
    ok: false,
    message: `launch gate: ${env.SITE_URL} is a production host and ${unreviewed.length} language entries are reviewed:false (${unreviewed.slice(0, 8).join(', ')}${unreviewed.length > 8 ? ', ...' : ''}). Get a native review and set reviewed:true (website/LAUNCH.md), or set ALLOW_UNREVIEWED_LANGS=1 to override on purpose.`,
  };
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const r = checkLaunchGate(process.env);
  (r.ok ? console.log : console.error)(r.message);
  process.exit(r.ok ? 0 : 1);
}
