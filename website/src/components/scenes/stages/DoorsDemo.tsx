'use client';

import { useEffect, useRef, useState, type ReactNode } from 'react';
import { scramble } from './scramble';
import styles from './Stage.module.css';

const DOORS = [
  { label: 'Palette', code: null },
  { label: 'Command line', code: `seyal --ctl pane.split '{"pane":"PANE_ID","dir":"right"}'` },
  { label: 'Socket', code: `{"id":2,"method":"pane.split","params":{"pane":"PANE_ID","dir":"right"}}` },
  { label: 'MCP', code: `seyal_pane_split\n{"pane":"PANE_ID","dir":"right"}` },
] as const;

/** Four ways in, one action. A radio group: arrow keys move between the ways, Home and End jump. */
export function DoorsDemo({ palette, result }: { palette: ReactNode; result: ReactNode }) {
  const [i, setI] = useState(0);
  const btns = useRef<(HTMLButtonElement | null)[]>([]);
  const code = useRef<HTMLElement>(null);
  const door = DOORS[i];
  useEffect(() => {
    if (door?.code && code.current) return scramble(code.current, door.code, 420);
  }, [door]);
  const pick = (n: number, focus = false) => {
    setI(n);
    if (focus) btns.current[n]?.focus();
  };
  return (
    <div className={styles.demo}>
      <div className={styles.seg} role="radiogroup" aria-label="Way in">
        {DOORS.map((d, k) => (
          <button
            key={d.label}
            ref={(el) => {
              btns.current[k] = el;
            }}
            type="button"
            role="radio"
            aria-checked={k === i}
            tabIndex={k === i ? 0 : -1}
            onClick={() => pick(k)}
            onKeyDown={(e) => {
              const n = DOORS.length;
              if (e.key === 'ArrowRight' || e.key === 'ArrowDown') {
                e.preventDefault();
                pick((k + 1) % n, true);
              } else if (e.key === 'ArrowLeft' || e.key === 'ArrowUp') {
                e.preventDefault();
                pick((k + n - 1) % n, true);
              } else if (e.key === 'Home') {
                e.preventDefault();
                pick(0, true);
              } else if (e.key === 'End') {
                e.preventDefault();
                pick(n - 1, true);
              }
            }}
          >
            {d.label}
          </button>
        ))}
      </div>
      <div className={styles.pair}>
        <div className={styles.door} aria-live="polite">
          {door?.code ? (
            <pre className={styles.code}>
              <code ref={code}>{door.code}</code>
            </pre>
          ) : (
            <figure className={styles.shot}>{palette}</figure>
          )}
        </div>
        <div className={styles.outcome}>
          <p className={styles.same} aria-hidden="true">
            Same action. Same result.
          </p>
          <figure className={styles.shot}>{result}</figure>
        </div>
      </div>
    </div>
  );
}
