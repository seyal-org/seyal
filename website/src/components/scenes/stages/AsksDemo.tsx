'use client';

// The focusable group takes the Y and N keys, the way the app does; the two buttons do the same with a pointer.
/* eslint-disable jsx-a11y/no-noninteractive-element-interactions, jsx-a11y/no-noninteractive-tabindex */

import { useEffect, useRef, useState, type ReactNode } from 'react';
import { scramble } from './scramble';
import styles from './Stage.module.css';

type Answer = 'waiting' | 'yes' | 'no';
const SAY: Record<Answer, string> = {
  waiting: 'Waiting for you. Press Y or N.',
  yes: 'Allowed once. It covers only this call.',
  no: 'Denied. Nothing ran.',
};

/** Press Y or N (the group takes keys while it has focus), or use the two keys. One approval, one call. */
export function AsksDemo({ ask, allowed }: { ask: ReactNode; allowed: ReactNode }) {
  const [answer, setAnswer] = useState<Answer>('waiting');
  const say = useRef<HTMLParagraphElement>(null);
  const root = useRef<HTMLDivElement>(null);
  const first = useRef(true);
  useEffect(() => {
    if (first.current) {
      first.current = false; // the opening line is already there: nothing to animate until an answer is given
      return;
    }
    if (say.current) return scramble(say.current, SAY[answer], 300);
  }, [answer]);
  const done = answer !== 'waiting';
  const choose = (a: Answer) => {
    if (!done) setAnswer(a);
  };
  return (
    <div
      ref={root}
      className={styles.demo}
      tabIndex={0}
      role="group"
      aria-label="Approval demo. Press Y to allow once, N to deny."
      onKeyDown={(e) => {
        if (e.metaKey || e.ctrlKey || e.altKey) return;
        const k = e.key.toLowerCase();
        if (k === 'y') {
          e.preventDefault();
          choose('yes');
        } else if (k === 'n') {
          e.preventDefault();
          choose('no');
        }
      }}
    >
      <figure className={styles.shot}>
        <div className={styles.frames}>
          <div data-on={answer === 'yes' ? undefined : ''}>{ask}</div>
          <div data-on={answer === 'yes' ? '' : undefined}>{allowed}</div>
        </div>
      </figure>
      <p className={styles.req} aria-hidden="true">
        <b>worktree.create</b> <span>name=fix-login</span> <span>base=main</span>
      </p>
      <div className={styles.keys}>
        <button type="button" className={styles.key} data-tone="yes" data-picked={answer === 'yes' ? '' : undefined} disabled={done} onClick={() => choose('yes')}>
          <b>Y</b>
          <span>Allow once</span>
        </button>
        <button type="button" className={styles.key} data-tone="no" data-picked={answer === 'no' ? '' : undefined} disabled={done} onClick={() => choose('no')}>
          <b>N</b>
          <span>Don&rsquo;t allow</span>
        </button>
        {done ? (
          <button
            type="button"
            className={styles.again}
            onClick={() => {
              setAnswer('waiting');
              root.current?.focus({ preventScroll: true });
            }}
          >
            Again
          </button>
        ) : null}
      </div>
      <p ref={say} className={styles.say} data-tone={answer === 'waiting' ? undefined : answer} aria-live="polite">
        {SAY.waiting}
      </p>
    </div>
  );
}
