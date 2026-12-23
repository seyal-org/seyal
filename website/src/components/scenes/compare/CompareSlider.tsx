'use client';

import { useEffect, useRef, type ReactNode } from 'react';
import { readMotion } from '@/lib/prefs';
import {
  clamp01,
  easeInOut,
  fractionForKey,
  fromValue,
  pressedSide,
  toValue,
  TOGGLE_MS,
  valueText,
  type Side,
} from './compare-math';
import styles from './Compare.module.css';

type Props = { before: ReactNode; after: ReactNode };

/**
 * Wipe between two server-rendered panes. The accessible control is a native `<input type="range">` laid over
 * the picture (pointer, touch and keyboard behaviour come from the browser; `touch-action: pan-y` keeps vertical
 * scrolling). The divider is drawn from one CSS variable (`--f`), written straight to the DOM, so dragging
 * causes no React renders. Before and After are a radio group that animates the divider. Without JS (or with
 * motion off) the CSS shows the two panes side by side and hides the range and the radios.
 */
export function CompareSlider({ before, after }: Props) {
  const box = useRef<HTMLDivElement>(null);
  const range = useRef<HTMLInputElement>(null);
  const group = useRef<HTMLFieldSetElement>(null);
  const state = useRef<{ f: number; raf: number; target: Side | null }>({ f: 0.5, raf: 0, target: null });

  useEffect(() => {
    const el = box.current;
    const input = range.current;
    const fs = group.current;
    if (!el || !input || !fs) return;
    const s = state.current;
    const radios = [...fs.querySelectorAll<HTMLInputElement>('input[type=radio]')];

    const paint = () => {
      el.style.setProperty('--f', s.f.toFixed(4));
      input.setAttribute('aria-valuetext', valueText(s.f));
      // While the divider travels to an end, the radio that was chosen stays chosen.
      const side = s.target ?? pressedSide(s.f);
      for (const r of radios) r.checked = r.value === side;
    };
    const set = (f: number) => {
      s.f = clamp01(f);
      input.value = String(toValue(s.f));
      paint();
    };
    const stop = () => {
      cancelAnimationFrame(s.raf);
      s.raf = 0;
      s.target = null;
      delete el.dataset.travel;
    };
    const animate = (to: number) => {
      stop();
      s.target = to === 1 ? 'before' : 'after';
      if (readMotion() === 'off') {
        set(to);
        s.target = null;
        return;
      }
      el.dataset.travel = '';
      const from = s.f;
      const t0 = performance.now();
      const step = (now: number) => {
        const t = clamp01((now - t0) / TOGGLE_MS);
        set(from + (to - from) * easeInOut(t));
        if (t < 1) s.raf = requestAnimationFrame(step);
        else {
          s.raf = 0;
          s.target = null;
          delete el.dataset.travel;
          paint();
        }
      };
      s.raf = requestAnimationFrame(step);
    };

    const onInput = () => {
      stop();
      s.f = fromValue(Number(input.value));
      paint();
    };
    // Arrows and Page keys move by 5 and 20 percent instead of a thousandth; Home and End stay native.
    const onKey = (e: KeyboardEvent) => {
      const next = fractionForKey(e.key, s.f);
      if (next === null) return;
      e.preventDefault();
      stop();
      set(next);
    };
    const onChange = (e: Event) => {
      const r = e.target as HTMLInputElement;
      if (r.checked) animate((r.value as Side) === 'before' ? 1 : 0);
    };

    input.addEventListener('input', onInput);
    input.addEventListener('keydown', onKey);
    fs.addEventListener('change', onChange);
    paint();
    return () => {
      stop();
      input.removeEventListener('input', onInput);
      input.removeEventListener('keydown', onKey);
      fs.removeEventListener('change', onChange);
    };
  }, []);

  return (
    <>
      <div ref={box} className={styles.cmp} data-compare>
        <div className={styles.after}>{after}</div>
        <div className={styles.before}>{before}</div>
        <div className={styles.handle} aria-hidden="true">
          <i />
        </div>
        <input
          ref={range}
          className={styles.range}
          type="range"
          min={0}
          max={1000}
          step={1}
          defaultValue={500}
          aria-label="Before and after divider. Left of it is a plain terminal, right of it is Seyal"
          aria-valuetext="50 percent plain terminal, 50 percent Seyal"
        />
      </div>
      <fieldset ref={group} className={styles.seg}>
        <legend className="sr-only">Show the plain terminal or Seyal</legend>
        <label>
          <input type="radio" name="compare-side" value="before" />
          <span>Before</span>
        </label>
        <label>
          <input type="radio" name="compare-side" value="after" />
          <span>After</span>
        </label>
      </fieldset>
    </>
  );
}
