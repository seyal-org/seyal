'use client';

import { useEffect, useRef, useState } from 'react';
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
        {side.kind === 'agents' ? (
          <span className={styles.bell}>
            Bell{n > 0 ? <span className={styles.badge}>{n}</span> : null}
          </span>
        ) : null}
      </header>
      {side.kind === 'agents' ? (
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
      ) : null}
      {side.kind === 'service' ? (
        <div className={styles.sbody}>
          <div className={styles.srow}>
            <span className={styles.dotDone} aria-hidden="true" />
            <div className={styles.tx}>
              <b>{state.texts.svc ?? 'Service running'}</b>
              <small>Owns every shell</small>
            </div>
          </div>
          <div className={styles.srow}>
            <span className={state.texts.win === 'Closed' ? styles.dotIdle : styles.dotDone} aria-hidden="true" />
            <div className={styles.tx}>
              <b>Window</b>
              <small>{state.texts.win ?? 'Open'}</small>
            </div>
          </div>
          <p className={styles.sideNote}>{side.note}</p>
        </div>
      ) : null}
      {side.kind === 'changes' ? (
        <div className={styles.sbody}>
          <div className={styles.seg} aria-hidden="true">
            <span className={styles.segOn}>Changes</span>
            <span>Files</span>
            <span>Activity</span>
          </div>
          <div className={styles.changes}>
            {state.shown.diff ? (
              side.diff.map((l, i) => (
                <div key={i} className={l.startsWith('+') ? styles.add : l.startsWith('-') ? styles.del : i === 0 ? styles.file : styles.hd}>
                  {l}
                </div>
              ))
            ) : (
              <span className={styles.m_d}>{side.empty}</span>
            )}
          </div>
        </div>
      ) : null}
    </aside>
  );
}

function Overlay({ def, state }: { def: DemoDef; state: DemoState }) {
  const o = def.overlay;
  if (!o) return null;
  const on = state.shown[o.id] === true;
  if (!on) return null;
  return o.kind === 'palette' ? (
    <div className={styles.overlay} aria-hidden="true">
      <div className={styles.q}>Search: {state.texts['pal-q'] ?? ''}</div>
      {o.items.map((it, i) => (
        <div key={it.label} className={`${styles.it} ${i === 0 ? styles.itOn : ''}`}>
          <span>{it.label}</span>
          <kbd>{it.key}</kbd>
        </div>
      ))}
    </div>
  ) : (
    <div className={`${styles.overlay} ${styles.appr}`} role="group" aria-label="Approval card, sample">
      <b>{o.title}</b>
      <small>{o.detail}</small>
      <div className={styles.abtn} aria-hidden="true">
        <span className={styles.sel}>Don’t allow</span>
        <span>Allow</span>
      </div>
    </div>
  );
}

/**
 * A sample terminal transcript. The server renders the final state, so with no JavaScript the whole
 * transcript is readable text. Replay types it again; the motion toggle (or the OS setting) makes
 * Replay jump straight to the final state. Nothing plays on its own.
 */
export function DemoPlayer({ def }: { def: DemoDef }) {
  const { motion } = usePrefs();
  const [state, setState] = useState<DemoState>(() => finalState(def));
  const [typing, setTyping] = useState<{ pane: string; text: string } | null>(null);
  const [playing, setPlaying] = useState(false);
  const [copied, setCopied] = useState(false);
  const run = useRef(0);
  const final = finalState(def);

  useEffect(() => () => void (run.current += 1), []);

  const skip = () => {
    run.current += 1;
    setTyping(null);
    setPlaying(false);
    setState(finalState(def));
  };

  const replay = async () => {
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
    }
  };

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
  return (
    <div className={styles.demoWrap} data-demo={def.id} data-playing={playing || undefined}>
      <div className={styles.pcard} data-win={state.texts.win === 'Closed' ? 'closed' : undefined}>
        <div className={`${styles.panes} ${styles[`cols_${cols}`]}`}>
          {def.panes.map((p) => (
            <Pane key={p.id} pane={p} state={state} typing={typing?.pane === p.id ? typing.text : null} ghost={playing ? final : null} final={!playing} />
          ))}
          <Side def={def} state={state} />
        </div>
        <Overlay def={def} state={state} />
      </div>
      <div className={styles.bar}>
        <button type="button" onClick={() => void replay()}>
          Replay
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
