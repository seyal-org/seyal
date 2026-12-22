'use client';

import { usePathname } from 'next/navigation';
import { useEffect } from 'react';
import type { ActiveAnalytics } from '@site/analytics/config.ts';

const boot = () => import('@site/analytics/boot.ts');
let loaded = false;

/**
 * The only analytics code in the shared bundle, and it is mounted only when a provider is configured. It
 * renders nothing. After two seconds, or the first press or key, it loads the real runtime
 * (`site/analytics/boot.ts`, its own chunk); later it tells the runtime about in-site navigations.
 */
export function AnalyticsTrigger({ config }: { config: ActiveAnalytics }) {
  const path = usePathname();
  useEffect(() => {
    const go = () => {
      loaded = true;
      void boot().then((m) => m.start(config));
    };
    const t = setTimeout(go, 2000);
    addEventListener('pointerdown', go, { once: true });
    addEventListener('keydown', go, { once: true });
    return () => {
      clearTimeout(t);
      removeEventListener('pointerdown', go);
      removeEventListener('keydown', go);
    };
  }, [config]);
  useEffect(() => {
    if (loaded) void boot().then((m) => m.navigate());
  }, [path]);
  return null;
}
