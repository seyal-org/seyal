'use client';

import { useEffect, useRef, type ReactNode } from 'react';
import { usePrefs } from '@/components/chrome/PrefsProvider';

/**
 * Wraps the screenshots. When motion is on it loads the engine (its own small chunk) and lets it move the
 * `[data-depth]` layers; motion off, or no IntersectionObserver, leaves them still. The HTML and the layout are
 * identical either way.
 */
export function Parallax({ children, className }: { children: ReactNode; className?: string | undefined }) {
  const ref = useRef<HTMLDivElement>(null);
  const { motion } = usePrefs();
  useEffect(() => {
    const el = ref.current;
    if (!el || motion === 'off' || typeof IntersectionObserver === 'undefined') return;
    let stop: (() => void) | undefined;
    let gone = false;
    void import('./parallax-engine').then((m) => {
      if (!gone) stop = m.startParallax(el);
    });
    return () => {
      gone = true;
      stop?.();
    };
  }, [motion]);
  return (
    <div ref={ref} className={className}>
      {children}
    </div>
  );
}
