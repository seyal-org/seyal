'use client';

import { useEffect, useRef, useState, type ReactNode } from 'react';
import { scramble } from './scramble';
import styles from './Stage.module.css';

const TEXT = ['Drag the task onto review.', 'Delivered. review is working.', 'review is done. implement has the result.'];

/**
 * Drag the task onto review (or press Enter on it). Three server-rendered captures crossfade: both idle, the
 * receiver working, the sender finished. Without JavaScript the first capture and the button text remain.
 */
export function HandoverDemo({ frames }: { frames: readonly [ReactNode, ReactNode, ReactNode] }) {
  const [phase, setPhase] = useState(0);
  const root = useRef<HTMLDivElement>(null);
  const zone = useRef<HTMLDivElement>(null);
  const task = useRef<HTMLButtonElement>(null);
  const flap = useRef<HTMLDivElement>(null);
  const timers = useRef<number[]>([]);
  const drag = useRef({ on: false, moved: false, sx: 0, sy: 0 });

  const first = useRef(true);
  useEffect(() => {
    if (first.current) {
      first.current = false; // the opening text is already there: nothing to animate until the phase changes
      return;
    }
    if (flap.current) return scramble(flap.current, TEXT[phase] ?? '', 300);
  }, [phase]);
  useEffect(() => () => timers.current.forEach(clearTimeout), []);

  const spent = phase > 0;
  const deliver = () => {
    if (spent) return;
    task.current?.style.removeProperty('transform');
    root.current?.removeAttribute('data-dragging');
    root.current?.removeAttribute('data-over');
    setPhase(1);
    timers.current.push(window.setTimeout(() => setPhase(2), 2400));
  };
  const reset = () => {
    timers.current.forEach(clearTimeout);
    timers.current = [];
    setPhase(0);
    task.current?.focus({ preventScroll: true });
  };
  const over = (x: number, y: number) => {
    const r = zone.current?.getBoundingClientRect();
    return !!r && x > r.left && x < r.right && y > r.top && y < r.bottom;
  };

  return (
    <div ref={root} className={styles.demo}>
      <figure className={styles.shot}>
        <div className={styles.frames}>
          {frames.map((f, i) => (
            <div key={i} data-on={phase === i ? '' : undefined}>
              {f}
            </div>
          ))}
        </div>
        <div ref={zone} className={styles.zone} aria-hidden="true">
          <span>Drop on review</span>
        </div>
        <div ref={flap} className={styles.flap} aria-live="polite">
          Drag the task onto review.
        </div>
      </figure>
      <div className={styles.tray}>
        <button
          ref={task}
          type="button"
          className={styles.task}
          data-spent={spent ? '' : undefined}
          aria-label="Task: review the new tests and report missing cases. Drag onto review, or press Enter to hand over."
          onPointerDown={(e) => {
            if (spent) return;
            drag.current = { on: true, moved: false, sx: e.clientX, sy: e.clientY };
            e.currentTarget.setPointerCapture(e.pointerId);
            e.currentTarget.setAttribute('data-drag', '');
          }}
          onPointerMove={(e) => {
            const d = drag.current;
            if (!d.on) return;
            const dx = e.clientX - d.sx;
            const dy = e.clientY - d.sy;
            if (!d.moved && Math.abs(dx) + Math.abs(dy) < 6) return;
            d.moved = true;
            root.current?.setAttribute('data-dragging', '');
            e.currentTarget.style.transform = `translate3d(${dx}px, ${dy}px, 0)`;
            if (over(e.clientX, e.clientY)) root.current?.setAttribute('data-over', '');
            else root.current?.removeAttribute('data-over');
          }}
          onPointerUp={(e) => {
            const d = drag.current;
            if (!d.on) return;
            d.on = false;
            e.currentTarget.removeAttribute('data-drag');
            if (!d.moved) return;
            if (over(e.clientX, e.clientY)) deliver();
            else {
              e.currentTarget.style.removeProperty('transform');
              root.current?.removeAttribute('data-dragging');
              root.current?.removeAttribute('data-over');
            }
          }}
          onClick={() => {
            if (!drag.current.moved) deliver();
            drag.current.moved = false;
          }}
        >
          <span className={styles.grip} aria-hidden="true" />
          <span>Review the new tests and report missing cases.</span>
        </button>
        {spent ? (
          <button type="button" className={styles.again} onClick={reset}>
            Again
          </button>
        ) : null}
      </div>
    </div>
  );
}
