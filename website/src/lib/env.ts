import { z } from 'zod';

// Build-time configuration. The host and domain are not decided yet, so one variable
// switches them: SITE_URL is the absolute origin, BASE_PATH the path prefix ('' or '/seyal').
const LOCAL_SITE_URL = 'http://127.0.0.1:8767';

const schema = z.object({
  SITE_URL: z
    .url({ protocol: /^https?$/ })
    .refine((u) => new URL(u).pathname === '/' && !u.includes('?') && !u.includes('#'), {
      message: 'SITE_URL must be an origin only (no path, query or fragment); put the path in BASE_PATH',
    }),
  BASE_PATH: z
    .string()
    .regex(/^(\/[A-Za-z0-9._~-]+)*$/, "BASE_PATH must be '' or start with '/' and not end with '/'"),
  // Search engine verification tokens, supplied at deploy time and never committed. Unset: nothing is emitted.
  GOOGLE_SITE_VERIFICATION: z.string().regex(/^[A-Za-z0-9_\-+=.]{8,200}$/, 'GOOGLE_SITE_VERIFICATION must be the token only (letters, digits, - _ + = .)').optional(),
  BING_SITE_VERIFICATION: z.string().regex(/^[A-Za-z0-9_\-+=.]{8,200}$/, 'BING_SITE_VERIFICATION must be the token only (letters, digits, - _ + = .)').optional(),
  HOST_TARGET: z.enum(['generic', 'github-pages', 'cloudflare', 'netlify', 'vercel', 'nginx']),
});

export type SiteEnv = {
  siteUrl: string;
  basePath: string;
  hostTarget: z.infer<typeof schema>['HOST_TARGET'];
  /** Verification tokens for the home page's meta tags; absent when the variable is unset. */
  verification: { google?: string; bing?: string };
};

/** Parse and validate. Production mode requires SITE_URL; other modes default to a local origin. */
export function parseEnv(raw: Record<string, string | undefined>, production: boolean): SiteEnv {
  const blank = (v: string | undefined) => (v === undefined || v === '' ? undefined : v);
  const siteUrl = blank(raw.SITE_URL);
  if (production && siteUrl === undefined) {
    throw new Error('SITE_URL is required for a production build (an origin such as https://example.org; use BASE_PATH for a path prefix)');
  }
  const result = schema.safeParse({
    SITE_URL: (siteUrl ?? LOCAL_SITE_URL).replace(/\/$/, '/'),
    BASE_PATH: raw.BASE_PATH ?? '',
    HOST_TARGET: blank(raw.HOST_TARGET) ?? 'generic',
    GOOGLE_SITE_VERIFICATION: blank(raw.GOOGLE_SITE_VERIFICATION),
    BING_SITE_VERIFICATION: blank(raw.BING_SITE_VERIFICATION),
  });
  if (!result.success) {
    throw new Error(`Invalid site configuration:\n${z.prettifyError(result.error)}`);
  }
  const d = result.data;
  return {
    siteUrl: new URL(d.SITE_URL).origin,
    basePath: d.BASE_PATH,
    hostTarget: d.HOST_TARGET,
    verification: {
      ...(d.GOOGLE_SITE_VERIFICATION ? { google: d.GOOGLE_SITE_VERIFICATION } : {}),
      ...(d.BING_SITE_VERIFICATION ? { bing: d.BING_SITE_VERIFICATION } : {}),
    },
  };
}

export function loadEnv(): SiteEnv {
  return parseEnv(process.env, process.env.NODE_ENV === 'production');
}
