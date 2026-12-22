'use client';

import { useEffect, useRef, type ReactNode } from 'react';

const NARROW = '(max-width: 959px)';

/**
 * The docs sidebar. Without JavaScript it is open on every screen. With it, it starts closed on narrow
 * screens (one tap opens it) and stays open on wide ones. State is set on the element, not in props, so
 * the visitor's own open/close choice is never overwritten by a re-render.
 */
export function NavDisclosure({ label, className, children }: { label: string; className: string; children: ReactNode }) {
  const ref = useRef<HTMLDetailsElement>(null);
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const mq = matchMedia(NARROW);
    const sync = () => {
      el.open = !mq.matches;
    };
    sync();
    mq.addEventListener('change', sync);
    return () => mq.removeEventListener('change', sync);
  }, []);
  return (
    <details ref={ref} className={className} open>
      <summary>{label}</summary>
      {children}
    </details>
  );
}
