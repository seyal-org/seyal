'use client';

import { useCallback, useEffect, useRef, useState } from 'react';
import { usePrefs } from '@/components/chrome/PrefsProvider';
import { planDuration, planWord, playWord, setWord } from '@/lib/splitflap';
import { PROCESS_STATES, type ProcessState } from '@site/states.ts';
import type { BoardRow } from '@site/demos.ts';
import styles from './NeedsYou.module.css';

/** Width of the status column in flap cells: the longest state word. */
const CELLS = Math.max(...Object.values(PROCESS_STATES).map((s) => s.label.length));
const ROW_GAP_MS = 350;
const label = (s: ProcessState) => PROCESS_STATES[s].label;

/**
 * The sample board. The server renders every row in its final state: the word as real text for assistive
 * technology (`.sr`) and as flap cells (`aria-hidden`). Once the board is on screen for the first time, and
 * motion is on, the words are put back to their starting state off-screen and flip to the final state once.
 * A Replay button repeats it. Nothing runs between plays.
 */
export function StatusBoard({ rows, hint }: { rows: readonly BoardRow[]; hint: React.ReactNode }) {
  const { motion } = usePrefs();
  const root = useRef<HTMLDivElement>(null);
  const run = useRef(0);
  const latest = useRef(0);
  const played = useRef(false);
  const [playing, setPlaying] = useState(false);
  const [announce, setAnnounce] = useState('');

  const rowEl = (id: string) => root.current?.querySelector<HTMLElement>(`[data-row="${id}"]`) ?? null;
  const cellsOf = (el: HTMLElement) => [...el.querySelectorAll<HTMLElement>('[data-fl]')];

  const show = useCallback(
    (state: (r: BoardRow) => ProcessState) => {
      for (const r of rows) {
        const el = rowEl(r.id);
        if (!el) continue;
        const s = state(r);
        el.dataset.state = s;
        setWord(cellsOf(el), label(s));
      }
    },
    [rows],
  );

  const finalText = useCallback(
    () => `Sample board. ${rows.map((r) => `${r.name}: ${label(r.to)}`).join('. ')}.`,
    [rows],
  );

  const play = useCallback(async () => {
    const id = ++run.current;
    const cancelled = () => run.current !== id;
    latest.current = id;
    setPlaying(true);
    setAnnounce('');
    show((r) => r.from);
    let t = 0;
    const jobs: Promise<void>[] = [];
    for (const r of rows) {
      if (r.from === r.to) continue;
      const el = rowEl(r.id);
      if (!el) continue;
      const start = t;
      const duration = planDuration(planWord(label(r.from), label(r.to)));
      t += Math.max(ROW_GAP_MS, duration * 0.5);
      jobs.push(
        (async () => {
          await new Promise((res) => setTimeout(res, start));
          if (cancelled()) return;
          el.dataset.state = r.to;
          await playWord(cellsOf(el), label(r.from), label(r.to), cancelled);
        })(),
      );
    }
    await Promise.all(jobs);
    // A run that was cancelled by the motion toggle still has to release the button; one replaced by a newer play must not.
    if (id === latest.current) setPlaying(false);
    if (cancelled()) return;
    show((r) => r.to);
    setAnnounce(finalText());
  }, [rows, show, finalText]);

  // First play: when the board is first seen, with motion on. Motion off keeps the server-rendered final state.
  useEffect(() => {
    const el = root.current;
    if (!el) return;
    if (motion === 'off') {
      run.current++;
      show((r) => r.to);
      return;
    }
    if (played.current || typeof IntersectionObserver === 'undefined') return;
    show((r) => r.from);
    const io = new IntersectionObserver(
      (entries) => {
        if (!entries.some((e) => e.isIntersecting)) return;
        io.disconnect();
        played.current = true;
        void play();
      },
      { threshold: 0.6 },
    );
    io.observe(el);
    return () => {
      io.disconnect();
      if (!played.current) show((r) => r.to);
    };
  }, [motion, play, show]);

  return (
    <div ref={root} className={styles.board}>
      <div className={styles.boardHead}>
        <span className={styles.sample}>Sample, not live</span>
        <span className={styles.hint}>{hint}</span>
      </div>
      <ul className={styles.rows}>
        {rows.map((r) => {
          const final = PROCESS_STATES[r.to];
          return (
            <li key={r.id} className={styles.row} data-row={r.id} data-state={r.to}>
              <span className={styles.dot} aria-hidden="true" />
              <span className={styles.name}>{r.name}</span>
              <code className={styles.proc}>{r.process}</code>
              <span className={styles.state}>
                <span className="sr-only">{final.label}</span>
                <span className={styles.word} aria-hidden="true">
                  {Array.from({ length: CELLS }, (_, i) => {
                    const ch = final.label[i] ?? ' ';
                    return (
                      <span key={i} className="fl" data-fl data-ch={ch}>
                        <span className="h t">
                          <b>{ch === ' ' ? '' : ch}</b>
                        </span>
                        <span className="h u">
                          <b>{ch === ' ' ? '' : ch}</b>
                        </span>
                      </span>
                    );
                  })}
                </span>
              </span>
            </li>
          );
        })}
      </ul>
      <div className={styles.foot}>
        <button type="button" className={styles.replay} onClick={() => void play()} disabled={playing}>
          Replay sample
        </button>
      </div>
      <p className="sr-only" role="status" aria-live="polite">
        {announce}
      </p>
    </div>
  );
}
