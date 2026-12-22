'use client';

import { usePathname } from 'next/navigation';
import { useEffect } from 'react';
import type { ActiveAnalytics } from '@site/analytics/config.ts';

const boot = () => import('@site/analytics/boot.ts');
let loaded = false;

/**
 * Mounted only when a provider is configured: without one, `next.config.ts` swaps this module for an empty
 * one, so none of this code is in the default build. It renders nothing. It remembers where the visit began,
 * and at idle time (or the first press or key) loads the runtime (`site/analytics/boot.ts`, its own chunk)
 * and hands that over; later it tells the runtime about in-site navigations.
 */
export function AnalyticsTrigger({ config }: { config: ActiveAnalytics }) {
  const path = usePathname();
  useEffect(() => {
    const landing = { href: location.href, referrer: document.referrer };
    const go = () => {
      loaded = true;
      void boot().then((m) => m.start(config, landing));
    };
    const ric = 'requestIdleCallback' in window;
    const idle = ric ? requestIdleCallback(go, { timeout: 2000 }) : window.setTimeout(go, 500);
    addEventListener('pointerdown', go, { once: true });
    addEventListener('keydown', go, { once: true });
    return () => {
      if (ric) cancelIdleCallback(idle);
      else clearTimeout(idle);
      removeEventListener('pointerdown', go);
      removeEventListener('keydown', go);
    };
  }, [config]);
  useEffect(() => {
    if (loaded) void boot().then((m) => m.navigate());
  }, [path]);
  return null;
}
