'use client';

import { useEffect, useRef, type ReactNode } from 'react';
import { usePrefs } from '@/components/chrome/PrefsProvider';
import styles from './Actions.module.css';

/**
 * The dark panel of the action section. The server-rendered diagram (children) is always in the page; when motion
 * is on and WebGL2 works, the animated canvas is loaded when the section is near the screen and laid over it.
 * Any failure (no WebGL2, chunk error, lost context) leaves or restores the diagram and tells the section to stop
 * reserving scroll length for the animation (`data-pin="off"`).
 */
export function ActionsPanel({ children }: { children: ReactNode }) {
  const panelRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const { motion } = usePrefs();

  useEffect(() => {
    const panel = panelRef.current;
    const canvas = canvasRef.current;
    const section = panel?.closest<HTMLElement>('[data-stage]');
    const pinEl = section?.firstElementChild as HTMLElement | null | undefined;
    if (!panel || !canvas || !section || !pinEl) return;
    let cancelled = false;
    let dispose: (() => void) | undefined;
    const layer = (l: 'static' | 'canvas') => {
      panel.dataset.view = l;
    };
    const pin = (on: boolean) => {
      if (on) delete section.dataset.pin;
      else section.dataset.pin = 'off';
    };
    layer('static');
    if (motion === 'off') {
      pin(true); // the CSS already shows the still layout for motion off
      return;
    }
    if (typeof WebGL2RenderingContext === 'undefined') {
      pin(false);
      return;
    }
    pin(true);
    const start = () => {
      void import('./engine')
        .then(({ ActionStage }) => {
          if (cancelled) return;
          const stage = new ActionStage({
            section,
            pin: pinEl,
            panel,
            canvas,
            onDrawn: () => layer('canvas'),
            onLost: () => {
              stage.dispose();
              dispose = undefined;
              layer('static');
              pin(false);
            },
          });
          dispose = () => stage.dispose();
        })
        .catch((e: unknown) => {
          console.info('Action scene not started, the diagram stays:', e instanceof Error ? e.message : e);
          layer('static');
          pin(false);
        });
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
      dispose?.();
      layer('static');
    };
  }, [motion]);

  return (
    <div ref={panelRef} className={styles.panel} data-view="static" data-testid="actions-panel">
      {children}
      <canvas ref={canvasRef} className={styles.canvas} aria-hidden="true" />
    </div>
  );
}
