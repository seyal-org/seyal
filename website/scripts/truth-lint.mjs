// Copy rules over the rendered site (CONTENT.md section 5, PRODUCTION-PLAN section 2 "Truth lint"), run on out/ after a build:
//   1. banned words; "fast" or "lightweight" only inside an element that links to baseline-perf
//   2. product names from the hashed denylist (site/denylist.sha256); a hit is reported by hash, never by name
//   3. no install command, archive link or star count while the Download state is "no public release"
//   4. no testimonial or logo-wall markup
//   5. "coding agents" never in a headline or a description (title, meta and JSON-LD descriptions, h1, the llms.txt and Markdown-twin lead line): agents are optional, not the product
//   6. no "download the app" style claim while the Download state is "no public release"
// Docs pages (the maintained docs corpus) are scanned for rules 1 and 2 too. Usage: node scripts/truth-lint.mjs [--dir out] | --self-test
import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join, relative } from 'node:path';
import { deniedHashes, loadDenylist } from '../site/denylist.ts';
import { deriveDownloadState, parseReleases } from '../site/releases-schema.ts';

const DOWNLOAD_STATE = deriveDownloadState(
  parseReleases(JSON.parse(readFileSync(new URL('../site/generated/releases.json', import.meta.url), 'utf8'))).releases,
);

const BANNED =
  /\b(revolutionary|seamless(ly)?|supercharge[sd]?|effortless(ly)?|blazing(ly)?|lightning|game-changing|next-gen|powerful|robust|cutting-edge|unleash(es|ed)?|magic(al)?|ai-powered|10x|world-class|best-in-class|simply|just works|delightful)\b/i;
const NEEDS_MEASUREMENT = /\b(fast|faster|fastest|lightweight)\b/i;
const INSTALL = /(brew\s+(install|tap)|\bcurl\s+[^<]*\|\s*(ba)?sh|\.zip\b|\bnpm\s+i(nstall)?\s+-g)/i;
/** Rule 5: where the product is described in one line. */
const AGENT_HEADLINE = /\bcoding[- ]agents?\b/i;
/** Rule 6: an invitation to download or get something that does not exist. */
const DOWNLOAD_CLAIM = /\bdownload[ \t]+(the[ \t]+)?(app|seyal|build)\b/i;
const SOCIAL = /\b(testimonials?|trusted by|\d[\d,.]*\s*k?\s+(github\s+)?stars?)\b/i;

const walk = (dir) => readdirSync(dir).flatMap((n) => (statSync(join(dir, n)).isDirectory() ? walk(join(dir, n)) : [join(dir, n)]));

/** Visible text of a page, with block-level boundaries kept as newlines. Scripts, styles and the Pagefind-less shell are dropped. */
function textOf(html) {
  return html
    .replace(/<(script|style|noscript|template)\b[\s\S]*?<\/\1[^>]*>/gi, ' ')
    .replace(/<\/(p|li|h[1-6]|div|section|td|th|tr|figcaption|dd|dt|pre)>/gi, '\n')
    .replace(/<[^>]+>/g, ' ')
    .replace(/&nbsp;|&#160;/g, ' ')
    .replace(/&#x27;|&#39;/g, "'")
    .replace(/&quot;/g, '"')
    .replace(/&amp;/g, '&') // last, so "&amp;quot;" stays "&quot;"
    .replace(/[ \t]+/g, ' ');
}

/** The innermost block element (p, li, td, dd, figcaption, h1..h6, span chips) around a match offset in the raw HTML. */
function blockAround(html, text, word) {
  const i = html.toLowerCase().indexOf(word.toLowerCase());
  if (i < 0) return '';
  const start = Math.max(html.lastIndexOf('<p', i), html.lastIndexOf('<li', i), html.lastIndexOf('<td', i), html.lastIndexOf('<h', i), html.lastIndexOf('<figcaption', i));
  const end = html.indexOf('</', i);
  return html.slice(Math.max(start, 0), end < 0 ? i + 400 : end + 600);
}

export function lintPage(name, html, { docs, state, deny }) {
  const problems = [];
  const text = textOf(html);
  for (const line of text.split('\n')) {
    const b = BANNED.exec(line);
    if (b) problems.push(`${name}: banned word "${b[0]}"`);
    const f = NEEDS_MEASUREMENT.exec(line);
    if (f && !/baseline-perf/.test(blockAround(html, text, f[0]))) problems.push(`${name}: "${f[0]}" without a link to a measurement (baseline-perf)`);
  }
  for (const h of deniedHashes(text, deny)) problems.push(`${name}: denied name (hash ${h.slice(0, 12)})`);
  if (state === 'no-public-release') {
    const d = DOWNLOAD_CLAIM.exec(text);
    if (d) problems.push(`${name}: "${d[0]}" while no public release exists`);
  }
  if (!docs) {
    if (SOCIAL.test(text)) problems.push(`${name}: testimonial or star-count wording`);
    if (state === 'no-public-release' && INSTALL.test(text)) problems.push(`${name}: install command or archive link while no public release exists`);
  }
  return problems;
}

/** Plain-text artifacts (llms*.txt, Markdown twins, robots, security.txt): the same word rules per line. "fast" needs baseline-perf on its own line. */
export function lintText(name, text, { docs, state, deny }) {
  const problems = [];
  for (const line of text.split('\n')) {
    const b = BANNED.exec(line);
    if (b) problems.push(`${name}: banned word "${b[0]}"`);
    const f = NEEDS_MEASUREMENT.exec(line);
    if (f && !/baseline-perf/.test(line)) problems.push(`${name}: "${f[0]}" without a link to a measurement (baseline-perf)`);
  }
  for (const h of deniedHashes(text, deny)) problems.push(`${name}: denied name (hash ${h.slice(0, 12)})`);
  if (state === 'no-public-release') {
    const d = DOWNLOAD_CLAIM.exec(text);
    if (d) problems.push(`${name}: "${d[0]}" while no public release exists`);
  }
  if (!docs) {
    if (SOCIAL.test(text)) problems.push(`${name}: testimonial or star-count wording`);
    if (state === 'no-public-release' && INSTALL.test(text)) problems.push(`${name}: install command or archive link while no public release exists`);
  }
  return problems;
}

const unescape = (s) => s.replace(/&quot;/g, '"').replace(/&#x27;|&#39;/g, "'").replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&amp;/g, '&'); // &amp; last, so &amp;lt; stays &lt;

/** Strings a reader never sees on the page but a search result, a social card or an agent does: <title>, meta text, og alt and JSON-LD values. */
export function metaStrings(html) {
  const out = [];
  const title = /<title>([\s\S]*?)<\/title>/.exec(html)?.[1];
  if (title) out.push(unescape(title));
  for (const m of html.matchAll(/<meta\s+(?:name|property)="(description|og:title|og:description|og:image:alt|twitter:title|twitter:description|twitter:image:alt)"\s+content="([^"]*)"/g)) out.push(unescape(m[2] ?? ''));
  for (const m of html.matchAll(/<script type="application\/ld\+json">([\s\S]*?)<\/script>/g)) {
    try {
      const walkJson = (v) => (typeof v === 'string' ? (/^https?:\/\//.test(v) ? [] : [v]) : v && typeof v === 'object' ? Object.values(v).flatMap(walkJson) : []);
      out.push(...walkJson(JSON.parse(m[1] ?? '')));
    } catch {
      out.push('(unparseable JSON-LD)');
    }
  }
  return out;
}

/** Rule 5 inputs of an HTML page: title, description metas, JSON-LD `description` values and the h1. */
export function headlineStrings(html) {
  const out = [];
  const title = /<title>([\s\S]*?)<\/title>/.exec(html)?.[1];
  if (title) out.push(unescape(title));
  for (const m of html.matchAll(/<meta\s+(?:name|property)="(description|og:title|og:description|twitter:title|twitter:description)"\s+content="([^"]*)"/g)) out.push(unescape(m[2] ?? ''));
  for (const m of html.matchAll(/<h1\b[^>]*>([\s\S]*?)<\/h1>/g)) out.push(unescape((m[1] ?? '').replace(/<[^>]+>/g, ' ')));
  for (const m of html.matchAll(/<script type="application\/ld\+json">([\s\S]*?)<\/script>/g)) {
    try {
      const find = (v) => (v && typeof v === 'object' ? Object.entries(v).flatMap(([k, x]) => (k === 'description' && typeof x === 'string' ? [x] : find(x))) : []);
      out.push(...find(JSON.parse(m[1] ?? '')));
    } catch { /* reported by the metadata rule */ }
  }
  return out;
}

export function lintHeadlines(name, strings) {
  return strings.filter((t) => AGENT_HEADLINE.test(t)).map((t) => `${name}: "coding agents" in a headline or description: ${t.slice(0, 80)}`);
}

const SKIP_DIRS = /^\/(pagefind|_next|images)\//;
const MARKETING_TWINS = /^\/raw\/(home|features|download|security|faq|about|privacy)\.md$/;

export function lintDir(dir, state = DOWNLOAD_STATE, deny = loadDenylist()) {
  const problems = [];
  let pages = 0;
  for (const file of walk(dir).filter((f) => f.endsWith('.html'))) {
    const name = '/' + relative(dir, file).replace(/index\.html$/, '');
    if (/^\/(404|_not-found)/.test(name)) continue;
    const html = readFileSync(file, 'utf8');
    if (/http-equiv="refresh"/i.test(html) && html.length < 2000) continue; // redirect stub
    pages += 1;
    const ctx = { docs: name.startsWith('/docs/') || name === '/docs/', state, deny };
    problems.push(...lintPage(name, html, ctx));
    problems.push(...lintText(`${name} (metadata)`, metaStrings(html).join('\n'), { ...ctx, docs: true }));
    // Marketing pages and the docs home describe the product; other docs pages may name coding agents where they are the subject.
    if (!ctx.docs || name === '/docs/') problems.push(...lintHeadlines(name, headlineStrings(html)));
  }
  for (const file of walk(dir).filter((f) => /\.(txt|md)$/.test(f))) {
    const name = '/' + relative(dir, file);
    if (SKIP_DIRS.test(name)) continue;
    pages += 1;
    const body = readFileSync(file, 'utf8');
    if (name === '/llms.txt' || MARKETING_TWINS.test(name)) problems.push(...lintHeadlines(name, body.split('\n').filter((l) => /^(# |> )/.test(l))));
    problems.push(...lintText(name, body, { docs: !(name === '/llms.txt' || MARKETING_TWINS.test(name) || name === '/robots.txt' || name.startsWith('/.well-known/')), state, deny }));
  }
  return { pages, problems };
}

function selfTest() {
  const deny = new Set([sha('zzquxel')]);
  const ctx = { docs: false, state: 'no-public-release', deny };
  const bad = (html) => lintPage('/x/', `<main>${html}</main>`, ctx);
  const cases = [
    ['banned word', '<p>A seamless tool.</p>', /banned word/],
    ['fast without link', '<p>It is fast.</p>', /without a link/],
    ['denied name', '<p>Better than ZzQuxel.</p>', /denied name/],
    ['install command', '<pre>brew install seyal</pre>', /install command/],
    ['star count', '<p>12k stars on GitHub</p>', /star-count/],
    ['testimonial', '<p>Testimonials</p>', /testimonial/],
  ];
  for (const [what, html, re] of cases) if (!bad(html).some((p) => re.test(p))) throw new Error(`self-test: ${what} was not reported`);
  if (bad('<p>It is <a href="/docs/baseline-perf/">fast</a> on one machine.</p>').length) throw new Error('self-test: a measured "fast" was reported');
  if (bad('<p>Plain words.</p>').length) throw new Error('self-test: clean text was reported');
  const text = (t, docs = false) => lintText('/x.txt', t, ctx2(docs));
  function ctx2(docs) {
    return { docs, state: 'no-public-release', deny };
  }
  const textCases = [
    ['banned word in text', 'A seamless tool.'],
    ['fast in text', 'It is fast.'],
    ['denied name in text', 'Compare with ZzQuxel.'],
    ['install in text', 'brew install seyal'],
  ];
  for (const [what, t] of textCases) if (text(t).length === 0) throw new Error(`self-test: ${what} was not reported`);
  if (text('It is fast, see baseline-perf.').length) throw new Error('self-test: a measured "fast" in text was reported');
  const metaHtml = '<head><title>Seamless | Seyal</title><meta name="description" content="Fine."/><script type="application/ld+json">{"a":{"b":"A robust thing"}}</script></head>';
  if (lintText('/m', metaStrings(metaHtml).join('\n'), ctx2(true)).length < 2) throw new Error('self-test: banned words in metadata or JSON-LD were not reported');
  if (!bad('<p>Download the app and run it.</p>').some((p) => /while no public release/.test(p))) throw new Error('self-test: a download claim was not reported');
  if (lintText('/d', 'Download Seyal now.', ctx2(true)).length === 0) throw new Error('self-test: a download claim in docs text was not reported');
  const agentHtml = '<head><title>Seyal</title><meta name="description" content="Run coding agents next to your shells."/></head><h1>Terminal</h1>';
  if (lintHeadlines('/h', headlineStrings(agentHtml)).length !== 1) throw new Error('self-test: "coding agents" in a description was not reported');
  if (lintHeadlines('/h', headlineStrings('<head><meta name="description" content="A native terminal. Agents are optional."/></head><h1>Terminal</h1>')).length) throw new Error('self-test: a clean description was reported');
  console.log('truth-lint self-test: 15 failing fixtures reported, 4 clean fixtures pass');
}
import { createHash } from 'node:crypto';
function sha(s) {
  return createHash('sha256').update(s).digest('hex');
}

if (process.argv[1] && import.meta.url === new URL(process.argv[1], 'file://').href) {
  if (process.argv.includes('--self-test')) selfTest();
  else {
    const i = process.argv.indexOf('--dir');
    const dir = i > 0 ? process.argv[i + 1] : 'out';
    const { pages, problems } = lintDir(dir);
    for (const p of problems) console.error(p);
    console.log(`truth-lint: ${pages} pages, state ${DOWNLOAD_STATE}, ${problems.length} problem(s)`);
    process.exit(problems.length ? 1 : 0);
  }
}
