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
/** Rows enter one after another, then the flaps turn, then the jump key is pressed. */
const ENTER_GAP_MS = 110;
const PRESS_MS = 220;
/** Below this width nothing autoplays (plan section 3): the final state shows, with a Play button. */
const SMALL = '(max-width: 820px)';
const label = (s: ProcessState) => PROCESS_STATES[s].label;

type Agent = BoardRow & { status: NonNullable<BoardRow['status']> };
const isAgent = (r: BoardRow): r is Agent => r.status !== null;

/**
 * The sample board. The server renders every row in its final state: for an agent the status word as real text
 * (`.sr-only`) plus `aria-hidden` flap cells, for any other program the plain word "Running". When the board
 * first comes into view on a wide screen, with motion on, the agents' words go back to their starting state
 * off-screen and flip to the final state once. Narrow screens and motion off keep the final state; the button
 * plays it on request. The button stays focusable while a play runs (aria-disabled), so focus is never lost.
 * Nothing runs between plays.
 */
export function StatusBoard({ rows, hint }: { rows: readonly BoardRow[]; hint: React.ReactNode }) {
  const { motion } = usePrefs();
  const root = useRef<HTMLDivElement>(null);
  const run = useRef(0);
  const latest = useRef(0);
  const played = useRef(false);
  const [playing, setPlaying] = useState(false);
  const [started, setStarted] = useState(false);
  const [announce, setAnnounce] = useState('');

  const rowEl = (id: string) => root.current?.querySelector<HTMLElement>(`[data-row="${id}"]`) ?? null;
  const cellsOf = (el: HTMLElement) => [...el.querySelectorAll<HTMLElement>('[data-fl]')];

  const show = useCallback(
    (state: (s: Agent['status']) => ProcessState) => {
      for (const r of rows.filter(isAgent)) {
        const el = rowEl(r.id);
        if (!el) continue;
        const s = state(r.status);
        el.dataset.state = s;
        setWord(cellsOf(el), label(s));
      }
    },
    [rows],
  );

  const finalText = useCallback(
    () =>
      `Sample board. ${rows
        .filter(isAgent)
        .map((r) => `${r.name}: ${label(r.status.to)}, ${r.status.source}`)
        .join('. ')}.`,
    [rows],
  );

  const play = useCallback(async () => {
    const id = ++run.current;
    const cancelled = () => run.current !== id;
    latest.current = id;
    setPlaying(true);
    setStarted(true);
    setAnnounce('');
    show((s) => s.from);
    const all = [...(root.current?.querySelectorAll<HTMLElement>('[data-row]') ?? [])];
    for (const el of all) {
      el.dataset.pre = '';
      el.removeAttribute('data-focus');
    }
    root.current?.removeAttribute('data-pressed');
    void root.current?.offsetHeight;
    all.forEach((el, i) => window.setTimeout(() => !cancelled() && el.removeAttribute('data-pre'), i * ENTER_GAP_MS));
    let t = all.length * ENTER_GAP_MS + 120;
    const jobs: Promise<void>[] = [];
    for (const r of rows.filter(isAgent)) {
      if (r.status.from === r.status.to) continue;
      const el = rowEl(r.id);
      if (!el) continue;
      const start = t;
      const duration = planDuration(planWord(label(r.status.from), label(r.status.to)));
      t += Math.max(ROW_GAP_MS, duration * 0.5);
      const { from, to } = r.status;
      jobs.push(
        (async () => {
          await new Promise((res) => setTimeout(res, start));
          if (cancelled()) return;
          el.dataset.state = to;
          await playWord(cellsOf(el), label(from), label(to), cancelled);
        })(),
      );
    }
    await Promise.all(jobs);
    // The jump key goes down, and the row that needs input is picked out.
    if (!cancelled()) {
      root.current?.setAttribute('data-pressed', '');
      await new Promise((res) => setTimeout(res, PRESS_MS));
      if (!cancelled()) {
        root.current?.removeAttribute('data-pressed');
        for (const r of rows.filter(isAgent)) if (r.status.to === 'needs') rowEl(r.id)?.setAttribute('data-focus', '');
      }
    }
    // A run cancelled by the motion toggle still has to release the button; one replaced by a newer play must not.
    if (id === latest.current) setPlaying(false);
    if (cancelled()) return;
    show((s) => s.to);
    setAnnounce(finalText());
  }, [rows, show, finalText]);

  const onPlay = () => {
    if (!playing) void play();
  };

  // First play: when the board first comes into view on a wide screen, with motion on. Motion off, or a narrow
  // screen, keeps the server-rendered final state and waits for the button.
  useEffect(() => {
    const el = root.current;
    if (!el) return;
    if (motion === 'off') {
      run.current++;
      show((s) => s.to);
      for (const r of el.querySelectorAll<HTMLElement>('[data-row]')) r.removeAttribute('data-pre');
      return;
    }
    if (played.current || typeof IntersectionObserver === 'undefined' || matchMedia(SMALL).matches) return;
    show((s) => s.from);
    for (const r of el.querySelectorAll<HTMLElement>('[data-row]')) r.dataset.pre = '';
    // Any part of the board inside the middle 70 percent of the viewport counts as seen; a visible-fraction
    // threshold could never be reached on a short screen.
    const io = new IntersectionObserver(
      (entries) => {
        if (played.current || !entries.some((e) => e.isIntersecting)) return;
        played.current = true;
        io.disconnect();
        void play();
      },
      { rootMargin: '-15% 0px -15% 0px' },
    );
    io.observe(el);
    return () => {
      io.disconnect();
      if (!played.current) {
        show((s) => s.to);
        for (const r of el.querySelectorAll<HTMLElement>('[data-row]')) r.removeAttribute('data-pre');
      }
    };
  }, [motion, play, show]);

  return (
    <div ref={root} className={styles.board} data-board="">
      <div className={styles.boardHead}>
        <span className={styles.sample}>Sample</span>
        <span className={styles.hint}>{hint}</span>
      </div>
      <ul className={styles.rows}>
        {rows.map((r) => {
          const final = r.status ? PROCESS_STATES[r.status.to] : null;
          return (
            <li key={r.id} className={styles.row} data-row={r.id} data-state={r.status ? r.status.to : 'running'}>
              <span className={styles.dot} aria-hidden="true" />
              <span className={styles.name}>{r.name}</span>
              <span className={styles.proc}>
                <code>{r.process}</code>
                {r.status ? <span className={styles.src}>status {r.status.source}</span> : null}
              </span>
              <span className={styles.state}>
                {final ? (
                  <>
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
                  </>
                ) : (
                  <span className={styles.running}>Running</span>
                )}
              </span>
            </li>
          );
        })}
      </ul>
      <div className={styles.foot}>
        <button type="button" className={styles.replay} onClick={onPlay} aria-disabled={playing}>
          {started ? 'Replay sample' : 'Play sample'}
        </button>
      </div>
      <p className="sr-only" role="status" aria-live="polite">
        {announce}
      </p>
    </div>
  );
}
