'use client';

import { useEffect } from 'react';

/** Renders nothing. Starts the scrollspy chunk after the page is interactive. */
export function TocSpy({ target }: { readonly target: string }) {
  useEffect(() => {
    let stop: (() => void) | undefined;
    let cancelled = false;
    void import('./scrollspy').then((m) => {
      const el = document.getElementById(target);
      if (!cancelled && el) stop = m.startScrollspy(el);
    });
    return () => {
      cancelled = true;
      stop?.();
    };
  }, [target]);
  return null;
}
