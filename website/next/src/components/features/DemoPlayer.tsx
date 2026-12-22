'use client';

import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from 'react';
import type { DemoDef, PaneDef } from '@site/feature-demos.ts';
import {
  applyStep,
  commandsOf,
  finalState,
  needsCount,
  parseMarks,
  resetState,
  type DemoState,
  type Line,
} from '@/lib/demo-engine';
import { usePrefs } from '@/components/chrome/PrefsProvider';
import { StatusDot } from './StatusChip';
import styles from './Features.module.css';

const wait = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));
const CANCELLED = Symbol('cancelled');

function Marked({ text }: { text: string }) {
  return (
    <>
      {parseMarks(text).map((s, i) =>
        s.cls ? (
          <span key={i} className={styles[`m_${s.cls}`]}>
            {s.text}
          </span>
        ) : (
          <span key={i}>{s.text}</span>
        ),
      )}
    </>
  );
}

function TermLines({ lines, typing, caret }: { lines: readonly Line[]; typing: string | null; caret: boolean }) {
  return (
    <>
      {lines.map((l, i) => (
        <div key={i} className={styles.ln}>
          {l.kind === 'cmd' ? (
            <>
              <span className={styles.ps}>$</span> <span>{l.text}</span>
            </>
          ) : (
            <Marked text={l.text} />
          )}
        </div>
      ))}
      {typing !== null ? (
        <div className={styles.ln}>
          <span className={styles.ps}>$</span> <span>{typing}</span>
          {caret ? <i className={styles.caret} /> : null}
        </div>
      ) : null}
    </>
  );
}

function Pane({ pane, state, typing, ghost, final }: { pane: PaneDef; state: DemoState; typing: string | null; ghost: DemoState | null; final: boolean }) {
  const st = state.status[pane.id] ?? '';
  return (
    <section className={styles.pane} aria-label={`${pane.name} terminal, sample`}>
      <header className={styles.ph}>
        <span className={`${styles.tile} ${pane.tile === 'agent' ? styles.tileAgent : ''}`} aria-hidden="true">
          {pane.tile === 'agent' ? '✦' : '>_'}
        </span>
        <b>{pane.name}</b>
        <span className={styles.sub}>{pane.sub}</span>
        {st ? <StatusDot st={st} /> : null}
      </header>
      <div className={styles.termWrap}>
        <div className={`${styles.term} ${styles[`h_${pane.size ?? 'md'}`]}`} role="group" aria-label={`${pane.name} sample transcript`} data-pane={pane.id}>
          <TermLines lines={state.lines[pane.id] ?? []} typing={typing} caret={!final} />
        </div>
        {ghost ? (
          <div className={`${styles.term} ${styles.ghost} ${styles[`h_${pane.size ?? 'md'}`]}`} aria-hidden="true">
            <TermLines lines={ghost.lines[pane.id] ?? []} typing={null} caret={false} />
          </div>
        ) : null}
      </div>
    </section>
  );
}

function Side({ def, state }: { def: DemoDef; state: DemoState }) {
  const side = def.side;
  if (!side) return null;
  const n = needsCount(def, state);
  return (
    <aside className={styles.side} aria-label={`${side.title}, sample`}>
      <header className={styles.ph}>
        <b>{side.title}</b>
        <span className={styles.bell}>
          Bell{n > 0 ? <span className={styles.badge}>{n}</span> : null}
        </span>
      </header>
      <div className={styles.sbody}>
        {side.rows.map((r) => {
          const st = state.status[r.id] ?? '';
          return (
            <div key={r.id} className={styles.srow} data-st={st}>
              <span className={`${styles.tile} ${styles.tileAgent}`} aria-hidden="true">
                ✦
              </span>
              <div className={styles.tx}>
                <b>{r.name}</b>
                <small>{r.sub}</small>
              </div>
              {st ? <StatusDot st={st} /> : null}
            </div>
          );
        })}
      </div>
    </aside>
  );
}

function Overlay({ def, state }: { def: DemoDef; state: DemoState }) {
  const o = def.overlay;
  if (!o || state.shown[o.id] !== true) return null;
  return (
    <div className={styles.overlay} aria-hidden="true">
      <div className={styles.q}>Search: {state.texts['pal-q'] ?? ''}</div>
      {o.items.map((it, i) => (
        <div key={it.label} className={`${styles.it} ${i === 0 ? styles.itOn : ''}`}>
          <span>{it.label}</span>
          <kbd>{it.key}</kbd>
        </div>
      ))}
    </div>
  );
}

const AUTOPLAY_QUERY = '(min-width: 820px)';
const isWide = () => window.matchMedia(AUTOPLAY_QUERY).matches;
function subscribeWide(cb: () => void) {
  const mq = window.matchMedia(AUTOPLAY_QUERY);
  mq.addEventListener('change', cb);
  return () => mq.removeEventListener('change', cb);
}

/**
 * A sample terminal transcript. The server renders the final state, so with no JavaScript the whole transcript is
 * readable text. On a wide screen with Motion on, it plays once when it first scrolls into view; Replay plays it again.
 * On a narrow screen, or with Motion off (the toggle or the OS setting), it stays on the final state and the button
 * says Play. Switching Motion off while it plays stops it at the final state. Nothing else ever starts it.
 */
export function DemoPlayer({ def }: { def: DemoDef }) {
  const { motion } = usePrefs();
  const [state, setState] = useState<DemoState>(() => finalState(def));
  const [typing, setTyping] = useState<{ pane: string; text: string } | null>(null);
  const [playing, setPlaying] = useState(false);
  const [copied, setCopied] = useState(false);
  const auto = useSyncExternalStore(subscribeWide, isWide, () => false);
  const [played, setPlayed] = useState(false);
  const run = useRef(0);
  const root = useRef<HTMLDivElement>(null);
  const final = finalState(def);

  useEffect(() => () => void (run.current += 1), []);

  const cancel = useCallback(() => {
    run.current += 1;
  }, []);

  const skip = useCallback(() => {
    cancel();
    setTyping(null);
    setPlaying(false);
    setState(finalState(def));
  }, [def, cancel]);

  const replay = useCallback(async () => {
    setPlayed(true);
    if (motion === 'off') return skip();
    const tok = ++run.current;
    const alive = () => {
      if (tok !== run.current) throw CANCELLED;
    };
    setPlaying(true);
    let s = resetState(def);
    setState(s);
    try {
      for (const step of def.script) {
        alive();
        if (step.op === 'wait') await wait(step.ms);
        else if (step.op === 'type') {
          for (let i = 1; i <= step.text.length; i++) {
            setTyping({ pane: step.pane, text: step.text.slice(0, i) });
            await wait(22);
            alive();
          }
          await wait(200);
          alive();
          setTyping(null);
          s = applyStep(s, step);
          setState(s);
        } else if (step.op === 'field') {
          for (let i = 1; i <= step.text.length; i++) {
            s = applyStep(s, { ...step, text: step.text.slice(0, i) });
            setState(s);
            await wait(70);
            alive();
          }
        } else {
          s = applyStep(s, step);
          setState(s);
          if (step.op === 'out') await wait(160);
        }
      }
      setPlaying(false);
    } catch (e) {
      if (e !== CANCELLED) throw e;
      if (document.documentElement.dataset.motion === 'off') skip();
    }
  }, [def, motion, skip]);

  // Motion switched off (toggle or OS) while a replay runs: the render below shows the final state at once and this
  // stops the loop, which then resets its own state.
  useEffect(() => {
    if (motion === 'off') cancel();
  }, [motion, cancel]);

  // Play once, the first time at least a third of the preview is on screen.
  const startOnView = useRef(replay);
  useEffect(() => {
    startOnView.current = replay;
  });
  useEffect(() => {
    const el = root.current;
    if (!el || played || !auto || motion === 'off' || typeof IntersectionObserver === 'undefined') return;
    const io = new IntersectionObserver(
      (entries) => {
        if (entries.some((e) => e.isIntersecting)) {
          io.disconnect();
          void startOnView.current();
        }
      },
      { threshold: 0.35 },
    );
    io.observe(el);
    return () => io.disconnect();
  }, [auto, played, motion]);

  const copy = async () => {
    try {
      await navigator.clipboard.writeText(commandsOf(def).join('\n'));
      setCopied(true);
      setTimeout(() => setCopied(false), 1600);
    } catch {
      setCopied(false);
    }
  };

  const cols = def.side ? 'side' : def.panes.length === 3 ? 'trio' : def.panes.length === 2 ? 'two' : 'one';
  const off = motion === 'off';
  const manual = !auto || off;
  const shown = off ? final : state;
  const isPlaying = playing && !off;
  return (
    <div ref={root} className={styles.demoWrap} data-demo={def.id} data-playing={isPlaying || undefined} data-played={played || undefined}>
      <div className={styles.pcard}>
        <div className={`${styles.panes} ${styles[`cols_${cols}`]}`}>
          {def.panes.map((p) => (
            <Pane key={p.id} pane={p} state={shown} typing={!off && typing?.pane === p.id ? typing.text : null} ghost={isPlaying ? final : null} final={!isPlaying} />
          ))}
          <Side def={def} state={shown} />
        </div>
        <Overlay def={def} state={shown} />
      </div>
      <div className={styles.bar}>
        <button type="button" onClick={() => void replay()}>
          {manual && !played ? 'Play' : 'Replay'}
        </button>
        <button type="button" onClick={skip}>
          Skip to the end
        </button>
        <button type="button" onClick={() => void copy()}>
          Copy commands
        </button>
        <span role="status" className={styles.copied}>
          {copied ? 'Copied' : ''}
        </span>
      </div>
      <p className={styles.cap}>{def.caption}</p>
    </div>
  );
}
