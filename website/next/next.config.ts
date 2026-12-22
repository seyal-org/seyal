import type { NextConfig } from 'next';
import { fileURLToPath } from 'node:url';
import { loadEnv } from './src/lib/env';

const env = loadEnv();

const config: NextConfig = {
  output: 'export',
  trailingSlash: true,
  images: { unoptimized: true },
  ...(env.basePath === '' ? {} : { basePath: env.basePath }),
  // Read by the search palette to find /pagefind/ under the base path.
  env: { NEXT_PUBLIC_BASE_PATH: env.basePath },
  productionBrowserSourceMaps: false,
  reactStrictMode: true,
  poweredByHeader: false,
  // Pin the workspace root: the repo also has website/package-lock.json (the Astro site).
  turbopack: { root: fileURLToPath(new URL('.', import.meta.url)) },
};

export default config;
