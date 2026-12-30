import type { NextConfig } from 'next';
import { fileURLToPath } from 'node:url';
import { loadAnalytics } from './src/lib/analytics';
import { BLOG_ENABLED } from './site/flags';
import { loadEnv } from './src/lib/env';

const env = loadEnv();
const analyticsOff = loadAnalytics().provider === 'none';
// With no analytics provider the trigger module is replaced by an empty server module, so the default build
// has no analytics code in any bundle (checked by e2e/analytics.spec.ts and npm run size).
const TRIGGER = '@/components/chrome/AnalyticsTrigger';
const TRIGGER_OFF = './src/components/chrome/AnalyticsTrigger.off.ts';

const config: NextConfig = {
  output: 'export',
  trailingSlash: true,
  images: { unoptimized: true },
  ...(env.basePath === '' ? {} : { basePath: env.basePath }),
  // Read by the search palette to find /pagefind/ under the base path.
  env: { NEXT_PUBLIC_BASE_PATH: env.basePath, NEXT_PUBLIC_BLOG_ENABLED: BLOG_ENABLED ? '1' : '0' },
  // The blog route files are page.blog.tsx / route.blog.ts: they are routes only when BLOG_ENABLED is on (site/flags.ts).
  pageExtensions: ['tsx', 'ts', ...(BLOG_ENABLED ? ['blog.tsx', 'blog.ts'] : [])],
  productionBrowserSourceMaps: false,
  reactStrictMode: true,
  poweredByHeader: false,
  // Pin the workspace root: the repo also has website/package-lock.json (the Astro site).
  turbopack: {
    root: fileURLToPath(new URL('.', import.meta.url)),
    ...(analyticsOff ? { resolveAlias: { [TRIGGER]: TRIGGER_OFF } } : {}),
  },
  webpack(config: { resolve: { alias: Record<string, string> } }) {
    if (analyticsOff) config.resolve.alias[TRIGGER] = fileURLToPath(new URL(TRIGGER_OFF, import.meta.url));
    return config;
  },
};

export default config;
