'use client';

import { useEffect, useLayoutEffect, useRef, type ReactNode } from 'react';
import { usePrefs } from '@/components/chrome/PrefsProvider';
import { keepPosition, trackPosition, restorePosition } from '@/lib/keep-position';
import styles from './Exploded.module.css';

/**
 * The dark panel of the exploded view. The server-rendered diagram (children) is always in the page. With motion on,
 * the 3D scene (its own chunk) is built when the section is near the screen and covers the diagram once its images
 * are decoded. Motion off, or a failure, leaves the diagram and drops the reserved scroll length (`data-pin="off"`).
 */
export function ExplodedPanel({ children, src }: { children: ReactNode; src: string }) {
  const panelRef = useRef<HTMLDivElement>(null);
  const { motion } = usePrefs();
  const first = useRef(true);
  useEffect(() => trackPosition(), []);
  // A motion change moves the layout (the scenes reserve scroll length only while motion is on): put the page back
  // before paint.
  useLayoutEffect(() => {
    if (first.current) first.current = false;
    else restorePosition();
  }, [motion]);

  useEffect(() => {
    const panel = panelRef.current;
    const section = panel?.closest<HTMLElement>('[data-stage]');
    const pin = section?.firstElementChild as HTMLElement | null | undefined;
    if (!panel || !section || !pin) return;
    let cancelled = false;
    let stop: (() => void) | undefined;
    panel.dataset.view = 'static';
    if (motion === 'off') {
      delete section.dataset.pin; // the CSS already shows the still layout for motion off
      return;
    }
    delete section.dataset.pin;
    const fail = (why?: unknown) => {
      if (why) console.info('Exploded view not started, the diagram stays:', why instanceof Error ? why.message : why);
      stop?.();
      stop = undefined;
      panel.dataset.view = 'static';
      keepPosition(() => {
        section.dataset.pin = 'off';
      });
    };
    const start = () => {
      void import('./engine')
        .then(({ startExploded }) => {
          if (cancelled) return;
          stop = startExploded({
            section,
            pin,
            panel,
            src,
            onReady: () => {
              panel.dataset.view = 'scene';
            },
            onFail: () => fail('image failed'),
          });
        })
        .catch(fail);
    };
    let io: IntersectionObserver | undefined;
    if (typeof IntersectionObserver === 'undefined') start();
    else {
      io = new IntersectionObserver(
        (entries) => {
          if (!entries.some((e) => e.isIntersecting)) return;
          io?.disconnect();
          start();
        },
        { rootMargin: '600px 0px' },
      );
      io.observe(section);
    }
    return () => {
      cancelled = true;
      io?.disconnect();
      stop?.();
      panel.dataset.view = 'static';
    };
  }, [motion, src]);

  return (
    <div ref={panelRef} className={styles.panel} data-view="static" data-testid="exploded-panel">
      {children}
    </div>
  );
}
