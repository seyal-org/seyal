// Structural SEO and agent-surface checks over a built out/ directory. Returns a list of problems (empty when clean).
// Used by scripts/check-seo.mjs (after `npm run build`, in make docs-check and CI) and tests/seo-out.test.ts.
// Word rules (banned words, names, install lines) live in scripts/truth-lint.mjs and cover the same artifacts.
import { PRODUCT_DESCRIPTION } from '../site/product.ts';
import { BLOG_ENABLED } from '../site/flags.ts';
import { existsSync, readdirSync, readFileSync, statSync } from 'node:fs';
import { join, relative } from 'node:path';
import { CRAWLERS } from '../site/crawlers.ts';
import { LLMS_FULL_MAX_BYTES, contactFromSecurityMd } from '../site/discovery.ts';
import { validateJsonLd } from '../site/jsonld-validate.ts';
import { OG_HEIGHT, OG_WIDTH } from '../site/og.ts';
import { DESCRIPTION_MAX, DESCRIPTION_MIN, TITLE_MAX } from '../site/seo.ts';

const walk = (dir) => readdirSync(dir).flatMap((n) => (statSync(join(dir, n)).isDirectory() ? walk(join(dir, n)) : [join(dir, n)]));
const unescape = (s) => s.replace(/&quot;/g, '"').replace(/&#x27;|&#39;/g, "'").replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&amp;/g, '&'); // &amp; last, so &amp;lt; stays &lt;
const EMAIL = /[\w.+-]+@[\w-]+\.[\w.-]+/;
const PRIVATE = /\/Users\/|\/home\/[a-z]|BEGIN [A-Z ]*PRIVATE KEY|ghp_[A-Za-z0-9]|AKIA[0-9A-Z]{12}/;

function meta(html, key) {
  const m = new RegExp(`<meta\\s+(?:name|property)="${key.replace(/[\\:.]/g, '\\$&')}"\\s+content="([^"]*)"`).exec(html);
  return m ? unescape(m[1] ?? '') : undefined;
}
const linkHref = (html, rel, type) => {
  const re = new RegExp(`<link\\s+rel="${rel}"(?:\\s+type="${type ?? '[^"]*'}")?\\s+href="([^"]*)"`);
  return re.exec(html)?.[1];
};
const visibleText = (html) => unescape(html.replace(/<(script|style)\b[\s\S]*?<\/\1>/gi, ' ').replace(/<[^>]+>/g, ' ')).replace(/\s+/g, ' ');

/** out-relative file of a URL on this site, or undefined for another origin. */
export function fileOfUrl(url, { siteUrl, basePath }) {
  const root = `${siteUrl}${basePath}`;
  if (!url.startsWith(`${root}/`) && url !== root) return undefined;
  const path = decodeURIComponent(url.slice(root.length).split(/[?#]/)[0] ?? '');
  return path.endsWith('/') || path === '' ? `${path.slice(1)}index.html` : path.slice(1);
}

/** The origin and base path a build was made for, read from its home page canonical (so a check never depends on the caller's environment). */
export function envOfBuild(dir) {
  const html = readFileSync(join(dir, 'index.html'), 'utf8');
  const canonical = linkHref(html, 'canonical');
  if (!canonical) throw new Error(`${dir}/index.html has no canonical link`);
  const u = new URL(canonical);
  return { siteUrl: u.origin, basePath: u.pathname.replace(/\/$/, '') };
}

export function checkSeo(dir, env, { publicRelease = false, now = new Date() } = {}) {
  const problems = [];
  const bad = (m) => problems.push(m);
  const exists = (rel) => existsSync(join(dir, rel));
  const root = `${env.siteUrl}${env.basePath}`;

  const htmlFiles = walk(dir).filter((f) => f.endsWith('.html') && !relative(dir, f).startsWith('pagefind'));
  const pages = [];
  for (const file of htmlFiles) {
    const rel = relative(dir, file);
    const html = readFileSync(file, 'utf8');
    if (rel === '404.html') {
      if (!/<meta name="robots" content="[^"]*noindex/.test(html)) bad('404.html: must be noindex');
      continue;
    }
    if (/http-equiv="refresh"/i.test(html) && html.length < 2000) {
      if (!/<meta name="robots" content="noindex"/.test(html)) bad(`/${rel}: redirect stub must be noindex`);
      if (!/<link rel="canonical" href="https?:\/\//.test(html)) bad(`/${rel}: redirect stub needs a canonical`);
      continue;
    }
    pages.push({ route: `/${rel.replace(/index\.html$/, '')}`, html });
  }

  const seen = { title: new Map(), description: new Map(), canonical: new Map() };
  const uniq = (kind, value, route) => {
    const prev = seen[kind].get(value);
    if (prev) bad(`${route}: ${kind} duplicates ${prev}`);
    else seen[kind].set(value, route);
  };

  for (const { route, html } of pages) {
    const at = route;
    if (!/<html lang="en"[ >]/.test(html)) bad(`${at}: <html lang="en"> missing`);
    if (/hreflang/i.test(html)) bad(`${at}: hreflang on a single-language site`);
    const title = unescape(/<title>([\s\S]*?)<\/title>/.exec(html)?.[1] ?? '');
    const description = meta(html, 'description') ?? '';
    const canonical = linkHref(html, 'canonical');
    if (!title) bad(`${at}: no title`);
    else if (title.length > TITLE_MAX) bad(`${at}: title is ${title.length} characters (limit ${TITLE_MAX})`);
    if (description.length < DESCRIPTION_MIN || description.length > DESCRIPTION_MAX) bad(`${at}: description is ${description.length} characters (${DESCRIPTION_MIN} to ${DESCRIPTION_MAX})`);
    if (canonical !== `${root}${route}`) bad(`${at}: canonical is ${canonical}, expected ${root}${route}`);
    if (!route.endsWith('/')) bad(`${at}: route without trailing slash`);
    uniq('title', title, at);
    // The docs index deliberately carries the one product description (site/product.ts), the same text as Home.
    if (!(route === '/docs/' && description === PRODUCT_DESCRIPTION)) uniq('description', description, at);
    uniq('canonical', canonical ?? '', at);
    if (/<meta name="robots" content="[^"]*noindex/.test(html)) bad(`${at}: indexable page marked noindex`);
    if (!meta(html, 'theme-color')) bad(`${at}: theme-color missing`);
    if (!linkHref(html, 'manifest')) bad(`${at}: manifest link missing`);
    if (BLOG_ENABLED && !/<link rel="alternate" type="application\/atom\+xml"/.test(html)) bad(`${at}: feed autodiscovery link missing`);
    // Open Graph and Twitter
    if (meta(html, 'og:title') !== title) bad(`${at}: og:title differs from title`);
    if (meta(html, 'og:description') !== description) bad(`${at}: og:description differs from description`);
    if (meta(html, 'og:url') !== canonical) bad(`${at}: og:url differs from canonical`);
    if (meta(html, 'og:site_name') !== 'Seyal') bad(`${at}: og:site_name`);
    if (meta(html, 'twitter:card') !== 'summary_large_image') bad(`${at}: twitter:card`);
    if (meta(html, 'twitter:title') !== title) bad(`${at}: twitter:title differs from title`);
    const image = meta(html, 'og:image');
    const alt = meta(html, 'og:image:alt') ?? '';
    if (!image) bad(`${at}: og:image missing`);
    else {
      const f = fileOfUrl(image, env);
      if (!f || !exists(f)) bad(`${at}: og:image ${image} does not resolve in out/`);
      else {
        const png = readFileSync(join(dir, f));
        if (png.readUInt32BE(16) !== OG_WIDTH || png.readUInt32BE(20) !== OG_HEIGHT) bad(`${at}: og:image is not ${OG_WIDTH}x${OG_HEIGHT}`);
      }
      if (meta(html, 'twitter:image') !== image) bad(`${at}: twitter:image differs from og:image`);
    }
    if (meta(html, 'og:image:width') !== String(OG_WIDTH) || meta(html, 'og:image:height') !== String(OG_HEIGHT)) bad(`${at}: og:image size tags`);
    if (alt.length < 10 || alt.length > 160) bad(`${at}: og:image:alt length ${alt.length}`);
    if (meta(html, 'twitter:image:alt') !== alt) bad(`${at}: twitter:image:alt differs from og:image:alt`);
    // Markdown twin
    const twin = linkHref(html, 'alternate', 'text/markdown');
    if (route.startsWith('/docs/') && !twin) bad(`${at}: no Markdown twin link`);
    if (twin) {
      const f = fileOfUrl(twin, env);
      if (!f || !exists(f)) bad(`${at}: Markdown twin ${twin} does not resolve`);
    }
    // Headings and images
    const levels = [...html.matchAll(/<h([1-6])[\s>]/g)].map((m) => Number(m[1]));
    if (levels.filter((l) => l === 1).length !== 1) bad(`${at}: ${levels.filter((l) => l === 1).length} h1 elements`);
    levels.forEach((l, i) => {
      if (i > 0 && l > (levels[i - 1] ?? 0) + 1) bad(`${at}: heading level jumps from h${levels[i - 1]} to h${l}`);
    });
    for (const m of html.matchAll(/<img\b[^>]*>/g)) {
      const tag = m[0];
      const a = /\salt="([^"]*)"/.exec(tag);
      if (!a) bad(`${at}: <img> without alt: ${tag.slice(0, 80)}`);
      else if (a[1].length > 160) bad(`${at}: alt text over 160 characters`);
    }
    // JSON-LD: exactly one block, valid
    const blocks = [...html.matchAll(/<script type="application\/ld\+json">([\s\S]*?)<\/script>/g)];
    if (blocks.length !== 1) bad(`${at}: ${blocks.length} JSON-LD blocks (expected 1)`);
    else {
      let doc;
      try {
        doc = JSON.parse(blocks[0][1]);
      } catch {
        bad(`${at}: JSON-LD does not parse`);
      }
      if (doc) {
        for (const p of validateJsonLd(doc, { publicRelease })) bad(`${at}: JSON-LD ${p}`);
        const faq = doc['@graph']?.find((n) => n['@type'] === 'FAQPage');
        if (faq) {
          // Compared without whitespace: inline elements (code spans) split the visible text differently from the plain string.
          const text = visibleText(html).replace(/\s+/g, '');
          for (const q of faq.mainEntity) if (!text.includes(q.acceptedAnswer.text.replace(/\s+/g, ''))) bad(`${at}: FAQPage answer is not in the visible text: ${q.name}`);
        }
        const crumbs = doc['@graph']?.find((n) => n['@type'] === 'BreadcrumbList');
        if (crumbs) for (const c of crumbs.itemListElement) if (!exists(fileOfUrl(c.item, env) ?? '')) bad(`${at}: breadcrumb ${c.item} does not resolve`);
      }
    }
    // Icons referenced by the page resolve
    for (const m of html.matchAll(/<link rel="(?:icon|apple-touch-icon)"[^>]*href="([^"]+)"/g)) {
      const f = fileOfUrl(new URL(m[1], root + '/').href, env);
      if (!f || !exists(f)) bad(`${at}: icon ${m[1]} does not resolve`);
    }
  }

  // sitemap
  if (!exists('sitemap.xml')) bad('sitemap.xml missing');
  else {
    const xml = readFileSync(join(dir, 'sitemap.xml'), 'utf8');
    const locs = [...xml.matchAll(/<loc>([^<]+)<\/loc>/g)].map((m) => unescape(m[1]));
    if (new Set(locs).size !== locs.length) bad('sitemap.xml: duplicate URLs');
    const want = new Set(pages.map((p) => `${root}${p.route}`));
    for (const l of locs) if (!want.has(l)) bad(`sitemap.xml: ${l} is not an indexable page (stub, 404 or missing)`);
    for (const w of want) if (!locs.includes(w)) bad(`sitemap.xml: ${w} is indexable but not listed`);
    for (const m of xml.matchAll(/<lastmod>([^<]+)<\/lastmod>/g)) if (!/^\d{4}-\d{2}-\d{2}$/.test(m[1])) bad(`sitemap.xml: bad lastmod ${m[1]}`);
  }

  // robots.txt
  if (!exists('robots.txt')) bad('robots.txt missing');
  else {
    const txt = readFileSync(join(dir, 'robots.txt'), 'utf8');
    if (!txt.includes(`Sitemap: ${root}/sitemap.xml`)) bad('robots.txt: no Sitemap line for sitemap.xml');
    for (const c of CRAWLERS) {
      const group = new RegExp(`User-agent: ${c.agent}\\n((?:(?:Allow|Disallow):[^\\n]*\\n)+)`).exec(txt)?.[1];
      if (!group) bad(`robots.txt: no group for ${c.agent}`);
      else if (c.allow && /^Disallow: \/$/m.test(group)) bad(`robots.txt: ${c.agent} is blocked but site/crawlers.ts allows it`);
      else if (!c.allow && !/^Disallow: \/$/m.test(group)) bad(`robots.txt: ${c.agent} is allowed but site/crawlers.ts blocks it`);
    }
  }

  // llms.txt (llmstxt.org shape)
  if (!exists('llms.txt')) bad('llms.txt missing');
  else {
    const txt = readFileSync(join(dir, 'llms.txt'), 'utf8');
    const lines = txt.split('\n');
    if (lines[0] !== '# Seyal') bad('llms.txt: first line must be "# Seyal"');
    const firstNonEmpty = lines.slice(1).find((l) => l.trim() !== '');
    if (!firstNonEmpty?.startsWith('> ')) bad('llms.txt: a blockquote summary must follow the H1');
    if (!/^Status: /m.test(txt)) bad('llms.txt: status line missing');
    if (lines.filter((l) => l.startsWith('# ')).length !== 1) bad('llms.txt: exactly one H1');
    let section = '';
    for (const l of lines) {
      if (l.startsWith('## ')) section = l;
      else if (l.startsWith('- ')) {
        const m = /^- \[([^\]]+)\]\(([^)]+)\)(: .+)?$/.exec(l);
        if (!section) bad(`llms.txt: list item outside an H2 section: ${l}`);
        if (!m) bad(`llms.txt: malformed list item: ${l}`);
        else {
          const f = fileOfUrl(m[2], env);
          if (!f) bad(`llms.txt: link leaves the site: ${m[2]}`);
          else if (!exists(f)) bad(`llms.txt: link does not resolve in out/: ${m[2]}`);
        }
      }
    }
    if (!lines.some((l) => l === '## Optional')) bad('llms.txt: Optional section missing');
  }
  if (!exists('llms-full.txt')) bad('llms-full.txt missing');
  else {
    const txt = readFileSync(join(dir, 'llms-full.txt'));
    if (txt.length > LLMS_FULL_MAX_BYTES) bad(`llms-full.txt is ${txt.length} bytes (cap ${LLMS_FULL_MAX_BYTES})`);
    const docsPages = pages.filter((p) => p.route.startsWith('/docs/')).length;
    const sources = txt.toString('utf8').split('\n').filter((l) => l.startsWith(`Source: ${root}/docs/`)).length;
    if (sources !== docsPages) bad(`llms-full.txt has ${sources} sources for ${docsPages} docs pages`);
  }

  // marketing twins: Markdown only, links resolve
  for (const name of ['home', 'features', 'download', 'security', 'faq', 'about', 'privacy']) {
    const rel = `raw/${name}.md`;
    if (!exists(rel)) {
      bad(`${rel} missing`);
      continue;
    }
    const txt = readFileSync(join(dir, rel), 'utf8');
    if (!/^# .+\n/.test(txt)) bad(`${rel}: must start with an H1`);
    const prose = txt.replace(/```[\s\S]*?```/g, '').replace(/`[^`]*`/g, '');
    if (/<\/?[a-z][a-z0-9]*(\s[^>]*)?>/i.test(prose)) bad(`${rel}: HTML in a Markdown twin`);
    for (const m of txt.matchAll(/\]\((https?:\/\/[^)]+)\)/g)) {
      const f = fileOfUrl(m[1], env);
      if (f && !exists(f)) bad(`${rel}: link does not resolve in out/: ${m[1]}`);
    }
  }

  // security.txt (RFC 9116)
  if (!exists('.well-known/security.txt')) bad('.well-known/security.txt missing');
  else {
    const txt = readFileSync(join(dir, '.well-known/security.txt'), 'utf8');
    const field = (k) => new RegExp(`^${k}: (.+)$`, 'm').exec(txt)?.[1];
    const contact = field('Contact');
    if (!contact || !/^https:\/\//.test(contact)) bad('security.txt: Contact must be an https URL');
    try {
      const policyFile = join(process.cwd(), '..', 'SECURITY.md');
      if (contact && existsSync(policyFile) && contact !== contactFromSecurityMd(readFileSync(policyFile, 'utf8'))) bad('security.txt: Contact differs from SECURITY.md');
    } catch (e) {
      bad(`security.txt: ${e.message}`);
    }
    const exp = Date.parse(field('Expires') ?? '');
    if (Number.isNaN(exp)) bad('security.txt: Expires missing or not a date');
    else if (exp <= now.getTime() || exp > now.getTime() + 366 * 864e5) bad('security.txt: Expires must be in the future and within a year');
    if (field('Canonical') !== `${env.siteUrl}/.well-known/security.txt`) bad('security.txt: Canonical must be the host-root location');
    if (!field('Policy')) bad('security.txt: Policy missing');
  }

  // manifest and favicon set
  if (!exists('manifest.webmanifest')) bad('manifest.webmanifest missing');
  else {
    try {
      const mf = JSON.parse(readFileSync(join(dir, 'manifest.webmanifest'), 'utf8'));
      for (const k of ['name', 'short_name', 'start_url', 'icons', 'theme_color', 'background_color']) if (!mf[k]) bad(`manifest: ${k} missing`);
      for (const i of mf.icons ?? []) {
        const f = fileOfUrl(new URL(i.src, `${env.siteUrl}/`).href, env);
        if (!f || !exists(f)) bad(`manifest: icon ${i.src} does not resolve`);
      }
    } catch {
      bad('manifest.webmanifest does not parse');
    }
  }
  for (const f of ['icon.svg', 'favicon-32.png', 'apple-touch-icon.png', 'icon-192.png', 'icon-512.png', 'icon-maskable-512.png']) if (!exists(f)) bad(`${f} missing`);

  // privacy: nothing personal or secret in a generated artifact
  for (const f of ['robots.txt', 'sitemap.xml', 'llms.txt', 'llms-full.txt', '.well-known/security.txt', ...['home', 'features', 'download', 'security', 'faq', 'about', 'privacy'].map((n) => `raw/${n}.md`)]) {
    if (!exists(f)) continue;
    const txt = readFileSync(join(dir, f), 'utf8');
    if (EMAIL.test(txt)) bad(`${f}: contains an e-mail address`);
    if (PRIVATE.test(txt)) bad(`${f}: contains a local path or credential pattern`);
  }
  return problems;
}
