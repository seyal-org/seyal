import type { MetadataRoute } from 'next';
import { loadEnv } from '@/lib/env';
import { THEME_COLORS } from '@site/prefs-script.ts';

export const dynamic = 'force-static';

// Icons come from scripts/make-icon.py --web-set (see ASSETS.md). Colours are the dark tokens.
export default function manifest(): MetadataRoute.Manifest {
  const bp = loadEnv().basePath;
  return {
    name: 'Seyal',
    short_name: 'Seyal',
    description: 'Seyal is a native terminal for everyday command-line work.',
    start_url: `${bp}/`,
    scope: `${bp}/`,
    display: 'browser',
    background_color: THEME_COLORS.dark,
    theme_color: THEME_COLORS.dark,
    icons: [
      { src: `${bp}/icon-192.png`, sizes: '192x192', type: 'image/png' },
      { src: `${bp}/icon-512.png`, sizes: '512x512', type: 'image/png' },
      { src: `${bp}/icon-maskable-512.png`, sizes: '512x512', type: 'image/png', purpose: 'maskable' },
      { src: `${bp}/icon.svg`, sizes: 'any', type: 'image/svg+xml' },
    ],
  };
}
