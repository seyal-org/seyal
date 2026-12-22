import type { NextConfig } from 'next';
import { loadEnv } from './src/lib/env';

const env = loadEnv();

const config: NextConfig = {
  output: 'export',
  trailingSlash: true,
  images: { unoptimized: true },
  ...(env.basePath === '' ? {} : { basePath: env.basePath }),
  productionBrowserSourceMaps: false,
  reactStrictMode: true,
  poweredByHeader: false,
};

export default config;
