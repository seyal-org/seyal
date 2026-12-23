// One typed policy for security headers, CSP, caching and redirects. `site/emit.ts` turns it into the
// format of the chosen host (HOST_TARGET). Dependency-free so Node can run it without a build step.
import { LEGACY_DOCS_REDIRECTS } from './legacy-redirects.ts';

export type Redirect = {
  readonly from: string;
  readonly to: string;
  /** 301 on hosts with redirect support; every host without it gets a meta-refresh stub. */
  readonly status: 301 | 302;
};

/**
 * Redirects: every legacy Starlight docs URL, generated from the docs file list (site/legacy-redirects.ts).
 * Paths are site-relative, start and end with '/', and exclude BASE_PATH.
 */
export const REDIRECTS: readonly Redirect[] = [...LEGACY_DOCS_REDIRECTS];

/** Build output named by content hash never changes. */
export const IMMUTABLE_PREFIX = '/_next/static/';
export const IMMUTABLE_CACHE = 'public, max-age=31536000, immutable';
/**
 * HTML must always be revalidated. Static hosts (Pages, Cloudflare, Netlify, Vercel) already default to
 * this, so only hosts without a default (nginx) get an explicit rule.
 */
export const HTML_CACHE = 'public, max-age=0, must-revalidate';

export const PERMISSIONS_POLICY = [
  'camera=()',
  'microphone=()',
  'geolocation=()',
  'usb=()',
  'payment=()',
  'browsing-topics=()',
  'interest-cohort=()',
].join(', ');

export const REFERRER_POLICY = 'strict-origin-when-cross-origin';

export type CspOptions = {
  /** Extra origins for connect-src: the analytics endpoint, only when a provider is configured. */
  readonly connectSrc?: readonly string[];
  /** Add upgrade-insecure-requests; only meaningful when the site is served over https. */
  readonly upgradeInsecure: boolean;
};

/**
 * Styles: `style-src 'self'` also forbids `style="..."` attributes present in the HTML. Decision (slice 2):
 * keep it, with no unsafe-inline or unsafe-hashes. Components render their final state from CSS classes and
 * never rely on a server-rendered style attribute; runtime values are set by client code through the CSSOM
 * (`element.style`, custom properties), which the CSP does not restrict. Motion components must follow this.
 */

/**
 * Directives that do not depend on the page, split from `script-src` which carries per-page hashes.
 * Header-capable hosts also send these (plus frame-ancestors) as a response header, so the browser
 * enforces the intersection of header and meta policy.
 */
export function staticDirectives(opts: CspOptions): string[] {
  const connect = ["'self'", ...(opts.connectSrc ?? [])].join(' ');
  return [
    "default-src 'self'",
    "style-src 'self'",
    "img-src 'self' data:",
    `connect-src ${connect}`,
    "font-src 'self'",
    "object-src 'none'",
    "base-uri 'self'",
    "form-action 'none'",
    ...(opts.upgradeInsecure ? ['upgrade-insecure-requests'] : []),
  ];
}

/** The page policy for `<meta http-equiv>`: static directives plus script-src with the page's inline-script hashes. */
export function metaCsp(scriptHashes: readonly string[], opts: CspOptions): string {
  const hashes = [...new Set(scriptHashes)].sort().map((h) => `'${h}'`);
  // 'wasm-unsafe-eval' lets the browser compile the search engine's WebAssembly module (Pagefind). It allows
  // no eval() and no inline script, only WebAssembly compilation of same-origin files.
  return [...staticDirectives(opts), ['script-src', "'self'", "'wasm-unsafe-eval'", ...hashes].join(' ')].join('; ');
}

/**
 * Header-only CSP. It holds what a meta tag cannot carry (frame-ancestors) and the directives that are
 * identical on every page. It deliberately has no default-src or script-src: per-page script hashes
 * live in the meta policy, and a header policy without them would block the page's own inline scripts.
 * connect-src repeats the meta policy's list so a header-capable host enforces it too (the browser applies both).
 */
export function headerCsp(opts: Pick<CspOptions, 'connectSrc'> = {}): string {
  return [
    "frame-ancestors 'none'",
    `connect-src ${["'self'", ...(opts.connectSrc ?? [])].join(' ')}`,
    "object-src 'none'",
    "base-uri 'self'",
    "form-action 'none'",
  ].join('; ');
}

export type Header = readonly [name: string, value: string];

export function securityHeaders(opts: Pick<CspOptions, 'connectSrc'> = {}): readonly Header[] {
  return [
    ['Content-Security-Policy', headerCsp(opts)],
    ['Referrer-Policy', REFERRER_POLICY],
    ['Permissions-Policy', PERMISSIONS_POLICY],
    ['X-Content-Type-Options', 'nosniff'],
    ['Cross-Origin-Opener-Policy', 'same-origin'],
    // HSTS is sent only where the host terminates TLS for the final domain; emitters add it for https sites.
  ];
}

/**
 * Points header-capable hosts' clients at the agent index (llms.txt, a proposal rather than a standard, so the
 * relation is the generic registered `describedby`). Hosts that cannot send headers rely on the page links and robots.txt.
 */
export const discoveryHeaders = (basePath: string): readonly Header[] => [['Link', `<${basePath}/llms.txt>; rel=describedby`]];

/** `Link: <canonical>; rel=canonical` for a Markdown twin, so the twin is not indexed as a duplicate of its page. */
export const canonicalLink = (canonicalUrl: string): Header => ['Link', `<${canonicalUrl}>; rel=canonical`];

export const TEXT_TYPE = 'text/plain; charset=utf-8';
export const MARKDOWN_TYPE = 'text/markdown; charset=utf-8';
export const XML_TYPE = 'application/xml; charset=utf-8';
/** Markdown twins all live below this prefix (site paths without BASE_PATH). */
export const RAW_PREFIX = '/raw/';

/**
 * Exact paths whose type a host may not guess: the discovery files. Static hosts rarely know `.md` and often omit the
 * charset of `.txt`; agents and crawlers read these files as UTF-8 text.
 */
export const TYPED_FILES: readonly (readonly [path: string, type: string])[] = [
  ['/robots.txt', TEXT_TYPE],
  ['/llms.txt', TEXT_TYPE],
  ['/llms-full.txt', TEXT_TYPE],
  ['/.well-known/security.txt', TEXT_TYPE],
  ['/sitemap.xml', XML_TYPE],
];

/** The headers of a site with no analytics endpoint. */
export const SECURITY_HEADERS: readonly Header[] = securityHeaders();

export const HSTS: Header = ['Strict-Transport-Security', 'max-age=31536000'];

/** Directives a <meta http-equiv="Content-Security-Policy"> ignores. Documented for the README and tests. */
export const META_CSP_UNSUPPORTED = ['frame-ancestors', 'report-uri', 'sandbox'] as const;
