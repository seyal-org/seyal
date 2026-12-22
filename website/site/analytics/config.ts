// Build-time analytics configuration, validated with zod. Nothing is on unless ANALYTICS_PROVIDER names it.
//   ANALYTICS_PROVIDER   none (default) | console | plausible
//   ANALYTICS_DOMAIN     the site name registered with the provider (required for plausible)
//   ANALYTICS_ENDPOINT   events URL; defaults to the provider's cloud endpoint, set it to use a proxy
//   ANALYTICS_WEB_VITALS_SAMPLE  share of visits that report web vitals, 0 to 1 (default 0.25)
import { z } from 'zod';

/** Plausible Cloud (EU) events endpoint: https://plausible.io/docs/events-api */
export const PLAUSIBLE_ENDPOINT = 'https://plausible.io/api/event';
export const DEFAULT_VITALS_SAMPLE = 0.25;

const blank = (v: string | undefined) => (v === undefined || v.trim() === '' ? undefined : v.trim());

const schema = z.object({
  ANALYTICS_PROVIDER: z.enum(['none', 'console', 'plausible']),
  ANALYTICS_DOMAIN: z
    .string()
    .regex(/^[a-z0-9]([a-z0-9.-]{0,251}[a-z0-9])?$/i, 'ANALYTICS_DOMAIN must be a host name such as example.org')
    .optional(),
  ANALYTICS_ENDPOINT: z
    .url({ protocol: /^https$/ })
    .refine((u) => !u.includes('#') && !new URL(u).username, 'ANALYTICS_ENDPOINT must be an https URL without credentials or fragment')
    .optional(),
  ANALYTICS_WEB_VITALS_SAMPLE: z.coerce.number().min(0).max(1),
});

export type AnalyticsConfig =
  | { readonly provider: 'none' }
  | { readonly provider: 'console'; readonly vitalsSample: number }
  | {
      readonly provider: 'plausible';
      readonly domain: string;
      readonly endpoint: string;
      /** The one host this build counts on: a copy served from any other host (preview, localhost) sends nothing. */
      readonly host: string;
      readonly vitalsSample: number;
    };

/** A configuration that sends or prints something. */
export type ActiveAnalytics = Exclude<AnalyticsConfig, { readonly provider: 'none' }>;

export const ANALYTICS_OFF: AnalyticsConfig = { provider: 'none' };

/**
 * Parse the environment. `siteUrl` is the validated SITE_URL; a plausible build counts only on its host.
 * Development (`next dev`) is always off: an explicit `development` flag means nothing is sent there.
 */
export function parseAnalyticsEnv(
  raw: Record<string, string | undefined>,
  siteUrl: string,
  mode: 'development' | 'production' | 'test' = 'production',
): AnalyticsConfig {
  const result = schema.safeParse({
    ANALYTICS_PROVIDER: blank(raw.ANALYTICS_PROVIDER) ?? 'none',
    ANALYTICS_DOMAIN: blank(raw.ANALYTICS_DOMAIN),
    ANALYTICS_ENDPOINT: blank(raw.ANALYTICS_ENDPOINT),
    ANALYTICS_WEB_VITALS_SAMPLE: blank(raw.ANALYTICS_WEB_VITALS_SAMPLE) ?? String(DEFAULT_VITALS_SAMPLE),
  });
  if (!result.success) throw new Error(`Invalid analytics configuration:\n${z.prettifyError(result.error)}`);
  const d = result.data;
  if (d.ANALYTICS_PROVIDER === 'none') return ANALYTICS_OFF;
  if (mode === 'development') return ANALYTICS_OFF;
  if (d.ANALYTICS_PROVIDER === 'console') return { provider: 'console', vitalsSample: d.ANALYTICS_WEB_VITALS_SAMPLE };
  if (d.ANALYTICS_DOMAIN === undefined) throw new Error('ANALYTICS_DOMAIN is required when ANALYTICS_PROVIDER=plausible');
  return {
    provider: 'plausible',
    domain: d.ANALYTICS_DOMAIN,
    endpoint: d.ANALYTICS_ENDPOINT ?? PLAUSIBLE_ENDPOINT,
    host: new URL(siteUrl).hostname,
    vitalsSample: d.ANALYTICS_WEB_VITALS_SAMPLE,
  };
}

/** Origins the page may connect to besides itself: the endpoint's origin, only for a configured provider. */
export function connectOrigins(cfg: AnalyticsConfig): string[] {
  return cfg.provider === 'plausible' ? [new URL(cfg.endpoint).origin] : [];
}
