// Fails when a security.txt (RFC 9116) expires within N days (default 30) or has already expired. Meant for the DEPLOYED file:
// the file is generated at each build (Expires = build date + 300 days), so a site that has not been rebuilt for ~270 days
// would publish a file that is about to lapse.
// Usage: node scripts/check-security-txt-fresh.mjs <https URL | file path> [--days 30]
//        node scripts/check-security-txt-fresh.mjs --self-test
import { readFileSync } from 'node:fs';

/** Problems with the file's Expires field, relative to `now` (empty when fresh). */
export function freshnessProblems(text, now = new Date(), days = 30) {
  const raw = /^Expires:\s*(.+)$/im.exec(text)?.[1]?.trim();
  if (!raw) return ['no Expires field'];
  const at = Date.parse(raw);
  if (Number.isNaN(at)) return [`Expires is not a date: ${raw}`];
  const left = (at - now.getTime()) / 864e5;
  if (left <= 0) return [`expired on ${raw}`];
  if (left < days) return [`expires in ${Math.floor(left)} days (${raw}), threshold ${days}`];
  return [];
}

async function main() {
  const args = process.argv.slice(2);
  if (args.includes('--self-test')) {
    const now = new Date('2027-01-01T00:00:00Z');
    const f = (d) => freshnessProblems(`Contact: https://example.org/\nExpires: ${new Date(now.getTime() + d * 864e5).toISOString()}\n`, now);
    if (f(300).length || f(31).length) throw new Error('self-test: a fresh file was reported');
    if (!f(29).length || !f(-1).length) throw new Error('self-test: an expiring or expired file was not reported');
    if (!freshnessProblems('Contact: x\n', now).length || !freshnessProblems('Expires: soon\n', now).length) throw new Error('self-test: a missing or invalid Expires was not reported');
    console.log('check-security-txt-fresh self-test: ok');
    return;
  }
  const target = args.find((a) => !a.startsWith('--'));
  if (!target) throw new Error('usage: check-security-txt-fresh.mjs <URL|file> [--days 30]');
  const di = args.indexOf('--days');
  const days = di >= 0 ? Number(args[di + 1]) : 30;
  const text = /^https:\/\//.test(target)
    ? await fetch(target, { redirect: 'follow' }).then((r) => (r.ok ? r.text() : Promise.reject(new Error(`${target}: HTTP ${r.status}`))))
    : readFileSync(target, 'utf8');
  const problems = freshnessProblems(text, new Date(), days);
  for (const p of problems) console.error(`${target}: ${p}`);
  console.log(`security.txt freshness: ${problems.length ? 'FAIL' : 'ok'} (${target})`);
  process.exit(problems.length ? 1 : 0);
}

if (process.argv[1] && import.meta.url === new URL(process.argv[1], 'file://').href) await main();
