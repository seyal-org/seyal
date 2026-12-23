'use client';

import { useEffect, useLayoutEffect, useRef, type ReactNode } from 'react';
import { usePrefs } from '@/components/chrome/PrefsProvider';
import { keepPosition, trackPosition, restorePosition } from '@/lib/keep-position';
import styles from './Actions.module.css';

/**
 * The field behind the action section: the server-rendered diagram (children) is always in the page. With motion on
 * and WebGL2 working, the animated canvas (made by the engine chunk, a fresh element for every start) is loaded when
 * the section is near the screen and laid over it, filling the whole stage. If it cannot start at all (no WebGL2,
 * chunk error) the section stops reserving scroll length (`data-pin="off"`, position kept). A lost context only
 * brings the diagram back: the stage keeps its size, and a restored context starts a fresh stage.
 */
export function ActionsPanel({ children }: { children: ReactNode }) {
  const fieldRef = useRef<HTMLDivElement>(null);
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
    const field = fieldRef.current;
    const section = field?.closest<HTMLElement>('[data-stage]');
    const pinEl = section?.firstElementChild as HTMLElement | null | undefined;
    if (!field || !section || !pinEl) return;
    let cancelled = false;
    let dispose: (() => void) | undefined;
    const view = (v: 'static' | 'canvas') => {
      field.dataset.view = v;
    };
    const pin = (on: boolean) =>
      keepPosition(() => {
        if (on) delete section.dataset.pin;
        else section.dataset.pin = 'off';
      });
    view('static');
    if (motion === 'off') {
      pin(true); // the CSS already shows the still layout for motion off
      return;
    }
    if (typeof WebGL2RenderingContext === 'undefined') {
      pin(false);
      return;
    }
    pin(true);
    const begin = () => {
      dispose?.();
      dispose = undefined;
      void import('./engine')
        .then(({ ActionStage }) => {
          if (cancelled) return;
          const stage = new ActionStage({
            section,
            pin: pinEl,
            field,
            canvasClass: styles.canvas ?? '',
            onDrawn: () => view('canvas'),
            onLost: () => view('static'),
            onRestored: () => {
              if (!cancelled) begin();
            },
          });
          dispose = () => stage.dispose();
        })
        .catch((e: unknown) => {
          console.info('Action scene not started, the diagram stays:', e instanceof Error ? e.message : e);
          view('static');
          pin(false);
        });
    };
    let io: IntersectionObserver | undefined;
    if (typeof IntersectionObserver === 'undefined') begin();
    else {
      io = new IntersectionObserver(
        (entries) => {
          if (!entries.some((e) => e.isIntersecting)) return;
          io?.disconnect();
          begin();
        },
        { rootMargin: '600px 0px' },
      );
      io.observe(section);
    }
    return () => {
      cancelled = true;
      io?.disconnect();
      dispose?.();
      view('static');
    };
  }, [motion]);

  return (
    <div ref={fieldRef} className={styles.field} data-view="static" data-testid="actions-panel">
      {children}
    </div>
  );
}
