import { parseAnalyticsEnv, type AnalyticsConfig } from '../../site/analytics/config.ts';
import { loadEnv } from './env';

/** Build-time analytics configuration. `none` unless ANALYTICS_PROVIDER names a provider (and never under `next dev`). */
export function loadAnalytics(): AnalyticsConfig {
  const mode = process.env.NODE_ENV === 'production' ? 'production' : process.env.NODE_ENV === 'test' ? 'test' : 'development';
  return parseAnalyticsEnv(process.env, loadEnv().siteUrl, mode);
}
