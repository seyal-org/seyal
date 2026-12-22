// Crawler policy (PRODUCTION-PLAN section 4, "AI crawler policy (Decided)"): everything public is open to every
// named crawler, training included, because the code and docs are Apache-2.0 and nothing on the site is private.
// Flip `allow` on one entry to close that crawler; `scripts/check-seo.mjs` and tests/discovery.test.ts follow this list.
// IETF AI-preference signals are drafts and are not emitted.

export type Crawler = {
  readonly agent: string;
  readonly purpose: 'search' | 'retrieval' | 'training';
  readonly allow: boolean;
};

const c = (agent: string, purpose: Crawler['purpose']): Crawler => ({ agent, purpose, allow: true });

export const CRAWLERS: readonly Crawler[] = [
  c('Googlebot', 'search'),
  c('Bingbot', 'search'),
  c('Applebot', 'search'),
  c('OAI-SearchBot', 'search'),
  c('Claude-SearchBot', 'search'),
  c('PerplexityBot', 'search'),
  c('ChatGPT-User', 'retrieval'),
  c('Claude-User', 'retrieval'),
  c('Perplexity-User', 'retrieval'),
  c('GPTBot', 'training'),
  c('ClaudeBot', 'training'),
  c('Google-Extended', 'training'),
  c('Applebot-Extended', 'training'),
  c('CCBot', 'training'),
];

/**
 * The 404 page (site-relative, without BASE_PATH). `/_next/` is deliberately NOT disallowed: crawlers need the CSS and
 * JavaScript to render pages (owner decision 2026-12-22, a deviation from PRODUCTION-PLAN section 4; see README).
 */
export const DISALLOWED_PATHS: readonly string[] = ['/404'];
