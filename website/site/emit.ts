// Postbuild emitters: policy -> files for the host named by HOST_TARGET. Pure string builders plus one
// `emitSite` that walks out/. Kept dependency-free (Node built-ins only) so scripts/postbuild.mjs can run
// it directly and vitest can golden-test every format.
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import {
  HSTS,
  HTML_CACHE,
  MARKDOWN_TYPE,
  RAW_PREFIX,
  TYPED_FILES,
  canonicalLink,
  discoveryHeaders,
  IMMUTABLE_CACHE,
  IMMUTABLE_PREFIX,
  securityHeaders,
  metaCsp,
  type CspOptions,
  type Header,
  type Redirect,
} from './policy.ts';

export type HostTarget = 'generic' | 'github-pages' | 'cloudflare' | 'netlify' | 'vercel' | 'nginx';

const escAttr = (s: string) => s.replace(/&/g, '&amp;').replace(/"/g, '&quot;').replace(/</g, '&lt;').replace(/>/g, '&gt;');

/** CSP source for one inline script: sha256 of its exact text. */
export function scriptHash(text: string): string {
  return `sha256-${createHash('sha256').update(text, 'utf8').digest('base64')}`;
}

const DATA_TYPES = /\btype\s*=\s*["']?(application\/(ld\+)?json|importmap|speculationrules)/i;

/** Hashes of every inline script that the browser would execute. External and data-block scripts need none. */
export function inlineScriptHashes(html: string): string[] {
  const out: string[] = [];
  for (const m of html.matchAll(/<script\b([^>]*)>([\s\S]*?)<\/script[^>]*>/gi)) {
    const attrs = m[1] ?? '';
    const body = m[2] ?? '';
    if (/\bsrc\s*=/i.test(attrs) || body.trim() === '' || DATA_TYPES.test(attrs)) continue;
    out.push(scriptHash(body));
  }
  return [...new Set(out)].sort();
}

const CSP_META = /<meta http-equiv="Content-Security-Policy"[^>]*>/i;
const CHARSET_META = /<meta charset=["']?utf-8["']?\s*\/?>/i;

/**
 * Put the policy as the first element after the charset declaration (charset must stay within the first
 * 1024 bytes, the policy comes before every script). Replaces an existing policy tag.
 */
export function injectMetaCsp(html: string, csp: string): string {
  const tag = `<meta http-equiv="Content-Security-Policy" content="${escAttr(csp)}"/>`;
  const cleaned = html.replace(CSP_META, '');
  const charset = CHARSET_META.exec(cleaned);
  if (charset) {
    const at = charset.index + charset[0].length;
    return cleaned.slice(0, at) + tag + cleaned.slice(at);
  }
  const head = /<head[^>]*>/i.exec(cleaned);
  if (!head) throw new Error('no <head> found: cannot place the Content-Security-Policy tag');
  const at = head.index + head[0].length;
  return cleaned.slice(0, at) + tag + cleaned.slice(at);
}

export type RedirectStubInput = { readonly to: string; readonly canonical: string };

/**
 * Keeps `#fragment` across the redirect (a meta refresh drops it). One inline script, allowed by its hash in
 * the stub's own policy; without JavaScript the refresh still lands on the page, only without the fragment.
 */
export const stubScript = (to: string): string => `location.replace(${JSON.stringify(to).replace(/</g, '\\u003c')}+location.hash)`;

/** A page for hosts without redirect support. Its own policy allows one hashed script and nothing else. */
export function redirectStub({ to, canonical }: RedirectStubInput): string {
  const script = stubScript(to);
  const policy = `default-src 'none'; script-src '${scriptHash(script)}'; base-uri 'none'; form-action 'none'`;
  return [
    '<!DOCTYPE html>',
    '<html lang="en"><head><meta charset="utf-8"/>',
    `<meta http-equiv="Content-Security-Policy" content="${escAttr(policy)}"/>`,
    '<meta name="viewport" content="width=device-width, initial-scale=1"/>',
    '<meta name="robots" content="noindex"/>',
    `<title>Moved</title>`,
    `<link rel="canonical" href="${escAttr(canonical)}"/>`,
    `<script>${script}</script>`,
    `<meta http-equiv="refresh" content="0;url=${escAttr(to)}"/>`,
    `</head><body><p>This page moved to <a href="${escAttr(to)}">${escAttr(to)}</a>.</p></body></html>`,
    '',
  ].join('\n');
}

export type EmitInput = {
  readonly basePath: string;
  readonly siteUrl: string;
  readonly redirects: readonly Redirect[];
  /** Analytics endpoint origins for connect-src; empty or absent when no provider is configured. */
  readonly connectSrc?: readonly string[];
  /** Markdown twins and the page each one duplicates (site paths without BASE_PATH, absolute canonical URLs). */
  readonly rawCanonicals?: readonly { readonly path: string; readonly canonical: string }[];
};

const https = (siteUrl: string) => siteUrl.startsWith('https://');
const headerList = (i: EmitInput): Header[] => [
  ...securityHeaders({ connectSrc: i.connectSrc ?? [] }),
  ...discoveryHeaders(i.basePath),
  ...(https(i.siteUrl) ? [HSTS] : []),
];
const rawList = (i: EmitInput) => [...(i.rawCanonicals ?? [])].sort((a, b) => a.path.localeCompare(b.path));
const withBase = (i: EmitInput, p: string) => `${i.basePath}${p}`;
const sortedRedirects = (i: EmitInput) => [...i.redirects].sort((a, b) => a.from.localeCompare(b.from));

/** Cloudflare Pages and Netlify share this format. */
export function headersFile(i: EmitInput): string {
  const lines = [
    '# Generated by site/emit.ts from site/policy.ts. Do not edit.',
    '# Page script hashes live in each page\'s meta Content-Security-Policy; this header adds what a meta tag cannot carry.',
    `${withBase(i, '')}/*`,
    ...headerList(i).map(([k, v]) => `  ${k}: ${v}`),
    '',
    `${withBase(i, IMMUTABLE_PREFIX)}*`,
    `  Cache-Control: ${IMMUTABLE_CACHE}`,
    '',
    // Each rule below adds to the catch-all above (Link is a list header, so the llms.txt link stays).
    ...TYPED_FILES.flatMap(([p, type]) => [withBase(i, p), `  Content-Type: ${type}`, '']),
    `${withBase(i, RAW_PREFIX)}*`,
    `  Content-Type: ${MARKDOWN_TYPE}`,
    '',
    ...rawList(i).flatMap((r) => [withBase(i, r.path), `  ${canonicalLink(r.canonical)[0]}: ${canonicalLink(r.canonical)[1]}`, '']),
  ];
  return lines.join('\n');
}

/**
 * `force` appends `!` to the status (`301!`), which Netlify needs: a redirect rule only wins over a file that exists at the
 * same path when it is forced, and every legacy URL has a redirect stub file (hosts without redirect support). Cloudflare Pages
 * takes the plain status; its precedence over an existing file was not verified, so there the stub (meta refresh and script) is the fallback.
 */
export function redirectsFile(i: EmitInput, force = false): string {
  const lines = ['# Generated by site/emit.ts from site/policy.ts. Do not edit.'];
  for (const r of sortedRedirects(i)) lines.push(`${withBase(i, r.from)} ${withBase(i, r.to)} ${r.status}${force ? '!' : ''}`);
  return `${lines.join('\n')}\n`;
}

export function vercelJson(i: EmitInput): string {
  const config = {
    trailingSlash: true,
    headers: [
      { source: `${withBase(i, '')}/(.*)`, headers: headerList(i).map(([key, value]) => ({ key, value })) },
      { source: `${withBase(i, IMMUTABLE_PREFIX)}(.*)`, headers: [{ key: 'Cache-Control', value: IMMUTABLE_CACHE }] },
      ...TYPED_FILES.map(([p, type]) => ({ source: withBase(i, p), headers: [{ key: 'Content-Type', value: type }] })),
      { source: `${withBase(i, RAW_PREFIX)}(.*)`, headers: [{ key: 'Content-Type', value: MARKDOWN_TYPE }] },
      ...rawList(i).map((r) => ({ source: withBase(i, r.path), headers: [{ key: 'Link', value: canonicalLink(r.canonical)[1] }] })),
    ],
    redirects: sortedRedirects(i).map((r) => ({
      source: withBase(i, r.from),
      destination: withBase(i, r.to),
      permanent: r.status === 301,
    })),
  };
  return `${JSON.stringify(config, null, 2)}\n`;
}

/** An include for a `server { }` block whose root is the out/ directory. */
export function nginxConf(i: EmitInput): string {
  const add = (pairs: readonly Header[]) => pairs.map(([k, v]) => `    add_header ${k} "${v}" always;`).join('\n');
  const base = i.basePath;
  const lines = [
    '# Generated by site/emit.ts from site/policy.ts. Do not edit.',
    '# Include inside a server block whose root is the exported out/ directory.',
    '# add_header is not inherited into a location that sets its own, so each location repeats the set.',
    `error_page 404 ${base}/404.html;`,
    '# The stock mime.types has no Markdown type and omits the charset of Markdown and XML.',
    'charset utf-8;',
    'charset_types text/plain text/markdown application/xml;',
    '',
    `location ^~ ${base}${IMMUTABLE_PREFIX} {`,
    add([...headerList(i), ['Cache-Control', IMMUTABLE_CACHE]]),
    '}',
    '',
    ...rawList(i).flatMap((r) => [
      `location = ${base}${r.path} {`,
      '    default_type text/markdown;',
      add([...headerList(i), ['Cache-Control', HTML_CACHE], canonicalLink(r.canonical)]),
      '}',
      '',
    ]),
    `location ^~ ${base}${RAW_PREFIX} {`,
    '    default_type text/markdown;',
    add([...headerList(i), ['Cache-Control', HTML_CACHE]]),
    '    try_files $uri =404;',
    '}',
    '',
    ...sortedRedirects(i).flatMap((r) => [`location = ${base}${r.from} {`, `    return ${r.status} ${base}${r.to};`, '}', '']),
    `location ${base || ''}/ {`,
    add([...headerList(i), ['Cache-Control', HTML_CACHE]]),
    '    try_files $uri $uri/index.html =404;',
    '}',
    '',
  ];
  return lines.join('\n');
}

export type EmitSiteInput = EmitInput & { readonly outDir: string; readonly deployDir: string; readonly hostTarget: HostTarget };
export type EmitSiteResult = { readonly pages: number; readonly stubs: number; readonly files: readonly string[] };

const walk = (dir: string): string[] =>
  readdirSync(dir).flatMap((n) => {
    const p = join(dir, n);
    return statSync(p).isDirectory() ? walk(p) : [p];
  });

function write(path: string, text: string) {
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, text);
}

/** Rewrite every HTML page with its meta CSP, write redirect stubs, then the host files. */
export function emitSite(i: EmitSiteInput): EmitSiteResult {
  const opts: CspOptions = { upgradeInsecure: https(i.siteUrl), connectSrc: i.connectSrc ?? [] };
  const files: string[] = [];
  const stubs = i.redirects.map((r) => {
    const target = `${i.basePath}${r.to}`;
    const path = join(i.outDir, r.from, 'index.html');
    write(path, redirectStub({ to: target, canonical: `${i.siteUrl}${target}` }));
    return path;
  });
  // Next also exports the not-found page as /404/ and /_not-found/, which hosts would serve with status 200.
  // Hosts serve 404.html with status 404 for every unknown path, so the extra copies are removed.
  if (existsSync(join(i.outDir, '404.html'))) {
    for (const dir of ['404', '_not-found']) rmSync(join(i.outDir, dir), { recursive: true, force: true });
  }
  const stubSet = new Set(stubs);
  let pages = 0;
  for (const file of walk(i.outDir).filter((f) => f.endsWith('.html') && !stubSet.has(f))) {
    const html = readFileSync(file, 'utf8');
    write(file, injectMetaCsp(html, metaCsp(inlineScriptHashes(html), opts)));
    pages += 1;
  }
  const t = i.hostTarget;
  if (t === 'cloudflare' || t === 'netlify') {
    write(join(i.outDir, '_headers'), headersFile(i));
    write(join(i.outDir, '_redirects'), redirectsFile(i, t === 'netlify'));
    files.push('_headers', '_redirects');
  } else if (t === 'vercel') {
    write(join(i.deployDir, 'vercel.json'), vercelJson(i));
    files.push('deploy/vercel.json');
  } else if (t === 'nginx') {
    write(join(i.deployDir, 'nginx.conf'), nginxConf(i));
    files.push('deploy/nginx.conf');
  }
  return { pages, stubs: stubs.length, files };
}

