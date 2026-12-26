// Launch gate: a production build for a real domain must not ship unreviewed transliterations.
// The canonical brand spelling and the documented Tamil source word are the only exceptions.
// Override on purpose with ALLOW_UNREVIEWED_LANGS=1 (the override is printed, so it shows in the build log).
// Usage: node scripts/launch-gate.mjs            (reads SITE_URL and ALLOW_UNREVIEWED_LANGS from the environment)
import { fileURLToPath } from 'node:url';
import { PUBLIC_LANGS } from '../site/public-langs.ts';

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
export function checkLaunchGate(env, langs = PUBLIC_LANGS) {
  const sourceName = (e) =>
    (e.code === 'en' && e.lang === 'en' && e.text === 'Seyal') ||
    (e.code === 'ta' && e.lang === 'ta' && e.text === 'செயல்' && e.origin === true);
  const unreviewed = langs.filter((e) => !e.reviewed && !sourceName(e)).map((e) => e.code);
  if (!isProductionHost(env.SITE_URL)) return { ok: true, message: `launch gate: ${env.SITE_URL ?? 'no SITE_URL'} is not a production host, skipped` };
  if (unreviewed.length === 0) return { ok: true, message: 'launch gate: public names are the canonical brand, documented Tamil source, or reviewed entries' };
  if (env.ALLOW_UNREVIEWED_LANGS === '1') {
    return { ok: true, message: `launch gate: OVERRIDDEN by ALLOW_UNREVIEWED_LANGS=1, ${unreviewed.length} unreviewed entries ship` };
  }
  return {
    ok: false,
    message: `launch gate: ${env.SITE_URL} is a production host and ${unreviewed.length} published language entries are reviewed:false (${unreviewed.slice(0, 8).join(', ')}${unreviewed.length > 8 ? ', ...' : ''}). Get a native review and set reviewed:true (website/LAUNCH.md), or set ALLOW_UNREVIEWED_LANGS=1 to override on purpose.`,
  };
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const r = checkLaunchGate(process.env);
  (r.ok ? console.log : console.error)(r.message);
  process.exit(r.ok ? 0 : 1);
}
