'use client';

import { useEffect, useRef } from 'react';
import { usePrefs } from '@/components/chrome/PrefsProvider';
import { decideMode } from './decide';
import styles from '../Hero.module.css';
import type { CellFieldRenderer } from './renderer';

const IDLE_TIMEOUT_MS = 2000;

/** Lets the browser run other tasks (input, paint) before the next step of the start-up. */
const yieldToMain = (): Promise<void> => {
  const s = (globalThis as { scheduler?: { yield?: () => Promise<void> } }).scheduler;
  return s?.yield ? s.yield() : new Promise((resolve) => setTimeout(resolve, 0));
};

/** Resolves when the browser is idle (or after the timeout), the host is on screen and the tab is visible. */
function whenReady(host: HTMLElement, cancelled: () => boolean): Promise<void> {
  const idle = new Promise<void>((resolve) => {
    // Safari has no requestIdleCallback.
    const ric = (window as { requestIdleCallback?: Window['requestIdleCallback'] }).requestIdleCallback;
    if (ric) ric(() => resolve(), { timeout: IDLE_TIMEOUT_MS });
    else window.setTimeout(resolve, 200);
  });
  const visible = new Promise<void>((resolve) => {
    const check = (isIntersecting: boolean) => isIntersecting && !document.hidden;
    if (typeof IntersectionObserver === 'undefined') return resolve();
    const io = new IntersectionObserver((entries) => {
      if (cancelled() || entries.some((e) => check(e.isIntersecting))) {
        io.disconnect();
        resolve();
      }
    });
    io.observe(host);
  });
  return Promise.all([idle, visible]).then(() => undefined);
}

/**
 * Client island over the server-rendered hero word. It loads the WebGL renderer after first paint and,
 * once the first frame is drawn, marks the host `data-layer="canvas"` so CSS hides the static word. Any
 * failure (no WebGL2, chunk error, context loss) leaves or restores `data-layer="static"`.
 */
export function CellField() {
  const anchorRef = useRef<HTMLSpanElement>(null);
  const tipRef = useRef<HTMLDivElement>(null);
  const rendererRef = useRef<CellFieldRenderer | null>(null);
  const { motion } = usePrefs();
  const motionRef = useRef(motion);

  useEffect(() => {
    motionRef.current = motion;
    rendererRef.current?.setMotion(motion);
  }, [motion]);

  useEffect(() => {
    const anchor = anchorRef.current;
    const host = anchor?.parentElement;
    if (!anchor || !host) return;
    let cancelled = false;
    // A fresh canvas for every start: a context released with loseContext() cannot be reused on the same element.
    let canvas: HTMLCanvasElement | null = null;
    const dropCanvas = () => {
      canvas?.remove();
      canvas = null;
    };
    const setLayer = (layer: 'static' | 'canvas') => {
      host.dataset.layer = layer;
    };
    setLayer('static');
    if (decideMode({ webgl2: typeof WebGL2RenderingContext !== 'undefined', motion: motionRef.current, lost: false }) === 'fallback') return;
    void whenReady(host, () => cancelled)
      .then(() => Promise.all([import('./renderer'), import('@site/public-langs.ts')]))
      .then(([{ CellFieldRenderer: Renderer }, { PUBLIC_LANGS }]) => {
        if (cancelled) return;
        const cv = document.createElement('canvas');
        cv.className = styles.herogl ?? '';
        cv.setAttribute('aria-hidden', 'true');
        cv.dataset.testid = 'hero-canvas';
        host.insertBefore(cv, anchor);
        canvas = cv;
        // If this throws, the canvas stays (hidden by the static layer, its context lost) until the island unmounts.
        const renderer = new Renderer({
          host,
          canvas: cv,
          tip: tipRef.current,
          langs: PUBLIC_LANGS,
          motion: motionRef.current,
          onDrawn: () => setLayer('canvas'),
          onLost: () => {
            rendererRef.current?.dispose();
            rendererRef.current = null;
            setLayer('static');
          },
        });
        rendererRef.current = renderer;
        return renderer.start(yieldToMain);
      })
      .catch((e: unknown) => {
        console.info('Hero canvas not started, the static word stays:', e instanceof Error ? e.message : e);
        setLayer('static');
      });
    return () => {
      cancelled = true;
      rendererRef.current?.dispose();
      rendererRef.current = null;
      dropCanvas();
    };
  }, []);

  return (
    <>
      <span ref={anchorRef} hidden />
      <div ref={tipRef} className={styles.tip} aria-hidden="true" />
    </>
  );
}
