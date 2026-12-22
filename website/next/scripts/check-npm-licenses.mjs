// Licence gate for the website lockfile. The allow list is read from the repository's deny.toml
// ([licenses] allow), so there is one source of truth. A package passes when its SPDX expression is
// satisfied by the allow list, or when a dated entry in npm-license-exceptions.toml covers it.
// Missing or UNLICENSED licences fail.
// Usage: node scripts/check-npm-licenses.mjs [package-lock.json] [--deny ../../deny.toml] [--exceptions file]
//        node scripts/check-npm-licenses.mjs --self-test
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const MAX_DAYS = 180;

export function parseAllowList(denyText) {
  const section = denyText.match(/^\[licenses\]\s*$([\s\S]*?)(?=^\[|$(?![\s\S]))/m);
  const allow = section?.[1].match(/^allow\s*=\s*\[([\s\S]*?)\]/m);
  if (!allow) throw new Error('deny.toml has no [licenses] allow list');
  return [...allow[1].replace(/#.*$/gm, '').matchAll(/"([^"]+)"/g)].map((m) => m[1]);
}

export function parseExceptions(text) {
  const entries = [];
  for (const block of text.split(/^\[\[exception\]\]\s*$/m).slice(1)) {
    const e = {};
    for (const line of block.split('\n')) {
      const m = line.match(/^(\w+)\s*=\s*(.+?)\s*$/);
      if (!m) continue;
      const [, k, v] = m;
      if (v.startsWith('[')) e[k] = [...v.matchAll(/"([^"]*)"/g)].map((x) => x[1]);
      else if (v.startsWith('"')) e[k] = v.slice(1, -1);
      else if (v === 'true' || v === 'false') e[k] = v === 'true';
      else e[k] = v;
    }
    entries.push(e);
  }
  return entries;
}

export function checkExceptionLedger(entries, today = new Date()) {
  const problems = [];
  entries.forEach((e, i) => {
    const tag = `exception ${i + 1} (${e.license ?? '?'})`;
    for (const f of ['license', 'packages', 'rationale', 'owner', 'expires', 'optional']) {
      if (e[f] === undefined || e[f] === '' || (Array.isArray(e[f]) && e[f].length === 0)) problems.push(`${tag}: missing ${f}`);
    }
    for (const p of e.packages ?? []) {
      if (p.includes('*') && !/^@[^/*]+\/[^*]+\*$/.test(p)) problems.push(`${tag}: wildcard only allowed as a trailing * after a scoped prefix: ${p}`);
    }
    const days = Math.ceil((new Date(`${e.expires}T00:00:00Z`) - today) / 86400000);
    if (Number.isNaN(days)) problems.push(`${tag}: bad expires date`);
    else if (days < 0) problems.push(`${tag}: EXPIRED on ${e.expires}`);
    else if (days > MAX_DAYS) problems.push(`${tag}: expires ${days} days away (limit ${MAX_DAYS})`);
  });
  return problems;
}

/** Is an SPDX expression satisfied by the allow list? OR = any, AND = all, WITH kept as one term. */
export function satisfies(expr, allow) {
  const set = new Set(allow);
  const clean = expr.replace(/[()]/g, ' ').trim();
  if (!clean) return false;
  return clean.split(/\s+OR\s+/).some((alt) => alt.split(/\s+AND\s+/).every((term) => set.has(term.trim())));
}

const nameOf = (path) => path.slice(path.lastIndexOf('node_modules/') + 'node_modules/'.length);
const covers = (pattern, name) => (pattern.endsWith('*') ? name.startsWith(pattern.slice(0, -1)) : pattern === name);

export function checkLockfile(lock, allow, exceptions) {
  const problems = [];
  const used = new Set();
  let count = 0;
  for (const [path, pkg] of Object.entries(lock.packages ?? {})) {
    if (path === '' || pkg.link) continue;
    count += 1;
    const name = nameOf(path);
    const license = typeof pkg.license === 'string' ? pkg.license : undefined;
    if (!license || /^UNLICENSED$|^SEE LICENSE/i.test(license)) {
      problems.push(`${name}: no usable licence (${license ?? 'none'})`);
      continue;
    }
    if (satisfies(license, allow)) continue;
    const ex = exceptions.find((e) => e.license === license && e.packages.some((p) => covers(p, name)));
    if (!ex) problems.push(`${name}: licence ${license} is outside the deny.toml allow list`);
    else if (ex.optional && !pkg.optional) problems.push(`${name}: excepted as optional but the lockfile marks it required`);
    else used.add(ex);
  }
  for (const e of exceptions) if (!used.has(e)) problems.push(`exception for ${e.license} (${e.packages.join(', ')}) matches nothing in the lockfile; remove it`);
  return { problems, count };
}

function selfTest() {
  const allow = ['MIT', 'Apache-2.0', 'BSD-3-Clause'];
  const lock = (packages) => ({ packages: { '': {}, ...packages } });
  const ok = [];
  const t = (name, cond) => { ok.push([name, cond]); };
  const bad = lock({ 'node_modules/evil': { license: 'GPL-3.0-only' } });
  t('GPL entry fails', checkLockfile(bad, allow, []).problems.some((p) => /evil.*GPL-3.0-only/.test(p)));
  t('missing licence fails', checkLockfile(lock({ 'node_modules/x': {} }), allow, []).problems.length === 1);
  t('UNLICENSED fails', checkLockfile(lock({ 'node_modules/x': { license: 'UNLICENSED' } }), allow, []).problems.length === 1);
  t('permissive passes', checkLockfile(lock({ 'node_modules/a': { license: 'MIT' }, 'node_modules/b': { license: '(MIT OR GPL-3.0-only)' } }), allow, []).problems.length === 0);
  t('AND needs every term', checkLockfile(lock({ 'node_modules/a': { license: 'MIT AND GPL-3.0-only' } }), allow, []).problems.length === 1);
  const ex = [{ license: 'LGPL-3.0-or-later', packages: ['@img/sharp-libvips-*'], optional: true }];
  const lgpl = (extra) => lock({ 'node_modules/@img/sharp-libvips-linux-x64': { license: 'LGPL-3.0-or-later', ...extra } });
  t('optional LGPL passes with exception', checkLockfile(lgpl({ optional: true }), allow, ex).problems.length === 0);
  t('required LGPL fails even with exception', checkLockfile(lgpl({}), allow, ex).problems.some((p) => /marks it required/.test(p)));
  t('exception does not cover other packages', checkLockfile(lock({ 'node_modules/other': { license: 'LGPL-3.0-or-later', optional: true } }), allow, ex).problems.length === 2);
  t('unused exception is reported', checkLockfile(lock({ 'node_modules/a': { license: 'MIT' } }), allow, ex).problems.length === 1);
  const day = (n) => new Date(Date.now() + n * 86400000).toISOString().slice(0, 10);
  const good = { license: 'X', packages: ['p'], optional: false, rationale: 'r', owner: 'o', expires: day(30) };
  t('valid ledger entry passes', checkExceptionLedger([good]).length === 0);
  t('expired entry fails', checkExceptionLedger([{ ...good, expires: day(-1) }]).some((p) => /EXPIRED/.test(p)));
  t('far-future entry fails', checkExceptionLedger([{ ...good, expires: day(400) }]).some((p) => /days away/.test(p)));
  t('bare wildcard fails', checkExceptionLedger([{ ...good, packages: ['*'] }]).some((p) => /wildcard/.test(p)));
  t('allow list parses from deny.toml text', parseAllowList('[licenses]\nallow = [\n "MIT", # c\n "ISC",\n]\nexceptions = []\n[bans]\nx = 1').join() === 'MIT,ISC');
  // End to end through files, as CI runs it.
  const dir = mkdtempSync(join(tmpdir(), 'lic-'));
  try {
    writeFileSync(join(dir, 'package-lock.json'), JSON.stringify(bad));
    const r = run(join(dir, 'package-lock.json'), resolve(here, '../../../deny.toml'), join(here, 'npm-license-exceptions.toml'), false);
    t('CLI path fails on the GPL fixture', r !== 0);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
  const failed = ok.filter(([, c]) => !c);
  for (const [n, c] of ok) console.log(`${c ? 'ok  ' : 'FAIL'} ${n}`);
  if (failed.length) process.exit(1);
  console.log(`licence self-test: ${ok.length} checks passed`);
}

function run(lockPath, denyPath, exPath, verbose = true) {
  const allow = parseAllowList(readFileSync(denyPath, 'utf8'));
  const exceptions = parseExceptions(readFileSync(exPath, 'utf8'));
  const ledger = checkExceptionLedger(exceptions);
  const { problems, count } = checkLockfile(JSON.parse(readFileSync(lockPath, 'utf8')), allow, exceptions);
  const all = [...ledger, ...problems];
  if (verbose) {
    if (all.length) console.error(`licence check FAILED (${all.length}):\n  ${all.join('\n  ')}`);
    else console.log(`licence check: ${count} packages in ${lockPath} satisfy the deny.toml allow list (${exceptions.length} dated exceptions)`);
  }
  return all.length ? 1 : 0;
}

if (process.argv.includes('--self-test')) selfTest();
else if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const args = process.argv.slice(2);
  const opt = (flag, dflt) => { const i = args.indexOf(flag); return i >= 0 ? args.splice(i, 2)[1] : dflt; };
  const deny = opt('--deny', resolve(here, '../../../deny.toml'));
  const exc = opt('--exceptions', join(here, 'npm-license-exceptions.toml'));
  process.exit(run(args[0] ?? 'package-lock.json', deny, exc));
}
