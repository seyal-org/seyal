'use client';

import { useEffect, useRef, type ReactNode } from 'react';
import { readMotion } from '@/lib/prefs';
import {
  easeInOut,
  fractionForKey,
  fractionFromPointer,
  percent,
  pressedSide,
  TOGGLE_MS,
  valueText,
  clamp01,
  type Side,
} from './compare-math';
import styles from './Compare.module.css';

type Props = { before: ReactNode; after: ReactNode };

/**
 * Wipe between two panes that are both server-rendered. The state lives in one CSS variable (`--f`) and a few
 * attributes that are written straight to the DOM, so dragging causes no React renders. Without JS the divider
 * rests at 50 percent and shows half of each pane; with motion off (toggle or OS) the CSS shows the two panes
 * side by side and hides the divider and the buttons.
 */
export function CompareSlider({ before, after }: Props) {
  const box = useRef<HTMLDivElement>(null);
  const handle = useRef<HTMLDivElement>(null);
  const buttons = useRef<HTMLDivElement>(null);
  const state = useRef({ f: 0.5, raf: 0, drag: false });

  useEffect(() => {
    const el = box.current;
    const h = handle.current;
    const seg = buttons.current;
    if (!el || !h || !seg) return;
    const s = state.current;

    const paint = () => {
      el.style.setProperty('--f', s.f.toFixed(4));
      h.setAttribute('aria-valuenow', String(percent(s.f)));
      h.setAttribute('aria-valuetext', valueText(s.f));
      const pressed = pressedSide(s.f);
      seg.querySelectorAll<HTMLButtonElement>('button[data-side]').forEach((b) => {
        b.setAttribute('aria-pressed', String(b.dataset.side === pressed));
      });
    };
    const set = (f: number) => {
      s.f = clamp01(f);
      paint();
    };
    const stop = () => {
      cancelAnimationFrame(s.raf);
      s.raf = 0;
    };
    const animate = (to: number) => {
      stop();
      if (readMotion() === 'off') return set(to);
      const from = s.f;
      const t0 = performance.now();
      const step = (now: number) => {
        const t = clamp01((now - t0) / TOGGLE_MS);
        set(from + (to - from) * easeInOut(t));
        s.raf = t < 1 ? requestAnimationFrame(step) : 0;
      };
      s.raf = requestAnimationFrame(step);
    };
    const at = (e: PointerEvent) => {
      const r = el.getBoundingClientRect();
      return fractionFromPointer(e.clientX, r.left, r.width);
    };

    const down = (e: PointerEvent) => {
      // Touch starts a drag only on the handle, so a swipe over the picture still scrolls the page.
      const onHandle = h.contains(e.target as Node);
      if (e.pointerType === 'touch' && !onHandle) return;
      if (e.pointerType === 'mouse' && e.button !== 0) return;
      stop();
      s.drag = true;
      try {
        (onHandle ? h : el).setPointerCapture(e.pointerId);
      } catch {
        // Capture can fail for a pointer that has already ended; the drag simply stops.
      }
      set(at(e));
      if (onHandle) h.focus({ preventScroll: true });
    };
    const move = (e: PointerEvent) => {
      if (s.drag) set(at(e));
    };
    const up = () => {
      s.drag = false;
    };
    const key = (e: KeyboardEvent) => {
      const next = fractionForKey(e.key, s.f);
      if (next === null) return;
      e.preventDefault();
      stop();
      set(next);
    };
    const click = (e: MouseEvent) => {
      const b = (e.target as HTMLElement).closest<HTMLButtonElement>('button[data-side]');
      if (b) animate((b.dataset.side as Side) === 'before' ? 1 : 0);
    };

    el.addEventListener('pointerdown', down);
    el.addEventListener('pointermove', move);
    el.addEventListener('pointerup', up);
    el.addEventListener('pointercancel', up);
    h.addEventListener('keydown', key);
    seg.addEventListener('click', click);
    paint();
    return () => {
      stop();
      el.removeEventListener('pointerdown', down);
      el.removeEventListener('pointermove', move);
      el.removeEventListener('pointerup', up);
      el.removeEventListener('pointercancel', up);
      h.removeEventListener('keydown', key);
      seg.removeEventListener('click', click);
    };
  }, []);

  return (
    <>
      <div ref={box} className={styles.cmp} data-compare>
        <div className={styles.after}>{after}</div>
        <div className={styles.before}>{before}</div>
        <div
          ref={handle}
          className={styles.handle}
          role="slider"
          tabIndex={0}
          aria-orientation="horizontal"
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={50}
          aria-valuetext="50 percent plain terminal, 50 percent Seyal"
          aria-label="Before and after divider. Left of it is a plain terminal, right of it is Seyal"
        >
          <i aria-hidden="true" />
        </div>
      </div>
      <div ref={buttons} className={styles.seg} role="group" aria-label="Show the plain terminal or Seyal">
        <button type="button" data-side="before" aria-pressed="false">
          Before
        </button>
        <button type="button" data-side="after" aria-pressed="false">
          After
        </button>
      </div>
    </>
  );
}
