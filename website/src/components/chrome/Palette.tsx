'use client';

import { useRouter } from 'next/navigation';
import { useEffect, useId, useRef, useState, type KeyboardEvent } from 'react';
import { DEFAULT_SOURCES, type PaletteResult, type PaletteSource } from './palette-sources';
import styles from './Palette.module.css';

type Props = {
  readonly onClose: () => void;
  readonly sources?: readonly PaletteSource[];
};

/**
 * Jump-to-anything dialog using the ARIA combobox pattern: the input owns focus, the listbox is
 * referenced with aria-controls and the highlighted option with aria-activedescendant. Focus is trapped
 * between the input and the close button; the provider inerts the page and restores focus on close.
 */
export default function Palette({ onClose, sources = DEFAULT_SOURCES }: Props) {
  const router = useRouter();
  const uid = useId();
  const listId = `${uid}-list`;
  const [query, setQuery] = useState('');
  const [results, setResults] = useState<PaletteResult[]>([]);
  const [active, setActive] = useState(0);
  // Sources that have not answered the current query yet; "No results" is only said when none are pending.
  const [done, setDone] = useState({ q: '', n: 0 });
  const pending = sources.length - (done.q === query ? done.n : 0);
  const dialogRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => inputRef.current?.focus(), []);

  // Tells the analytics runtime (when it is loaded) that search was opened. It never sees the query.
  useEffect(() => {
    document.dispatchEvent(new CustomEvent('seyal:evt', { detail: { name: 'docs_search_open' } }));
  }, []);

  // A press outside the dialog closes it (the backdrop is not a control, so no handler on it).
  useEffect(() => {
    const onDown = (e: MouseEvent) => {
      if (e.target instanceof Node && !dialogRef.current?.contains(e.target)) onClose();
    };
    document.addEventListener('mousedown', onDown);
    return () => document.removeEventListener('mousedown', onDown);
  }, [onClose]);

  useEffect(() => {
    let stale = false;
    // Each source shows its results as soon as it answers (pages at once; docs search after its index loads),
    // in source order, so a slow source never holds back or reorders what is already listed.
    const groups: PaletteResult[][] = sources.map(() => []);
    const answered = () => setDone((d) => ({ q: query, n: (d.q === query ? d.n : 0) + 1 }));
    sources.forEach((source, n) => {
      void Promise.resolve(source.search(query)).then(
        (found) => {
          if (stale) return;
          answered();
          groups[n] = found;
          setResults(groups.flat().slice(0, 40));
          if (n === 0) setActive(0);
        },
        () => {
          if (stale) return;
          answered();
        },
      );
    });
    return () => {
      stale = true;
    };
  }, [query, sources]);

  const optionId = (n: number) => `${uid}-opt-${n}`;
  const go = (r: PaletteResult | undefined) => {
    if (!r) return;
    onClose();
    router.push(r.href);
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    // Keys while an input method is composing belong to the composition (Enter confirms a candidate).
    if (e.nativeEvent.isComposing || e.keyCode === 229) return;
    if (e.key === 'Escape') {
      e.preventDefault();
      onClose();
    } else if (e.key === 'ArrowDown') {
      e.preventDefault();
      setActive((n) => Math.min(results.length - 1, n + 1));
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      setActive((n) => Math.max(0, n - 1));
    } else if (e.key === 'Enter' && e.target === inputRef.current) {
      e.preventDefault();
      go(results[active]);
    } else if (e.key === 'Tab') {
      const items = Array.from(dialogRef.current?.querySelectorAll<HTMLElement>('input, button') ?? []);
      const first = items[0];
      const last = items[items.length - 1];
      if (!first || !last) return;
      if (e.shiftKey && document.activeElement === first) {
        e.preventDefault();
        last.focus();
      } else if (!e.shiftKey && document.activeElement === last) {
        e.preventDefault();
        first.focus();
      }
    }
  };

  useEffect(() => {
    document.getElementById(optionId(active))?.scrollIntoView?.({ block: 'nearest' });
  });

  return (
    <div className={styles.back}>
      {/* The dialog handles keys that bubble from its input and close button. */}
      {/* eslint-disable-next-line jsx-a11y/no-noninteractive-element-interactions */}
      <div ref={dialogRef} className={styles.dialog} role="dialog" aria-modal="true" aria-label="Jump to anything" onKeyDown={onKeyDown}>
        <div className={styles.head}>
          <input
            ref={inputRef}
            className={styles.input}
            type="text"
            role="combobox"
            aria-expanded={results.length > 0}
            aria-controls={results.length > 0 ? listId : undefined}
            aria-autocomplete="list"
            aria-activedescendant={results.length > 0 ? optionId(active) : undefined}
            aria-label="Search pages"
            placeholder="Jump to a page"
            autoComplete="off"
            spellCheck={false}
            value={query}
            onChange={(e) => setQuery(e.target.value)}
          />
          <button type="button" className={styles.close} onClick={onClose}>
            <span aria-hidden="true">Esc</span>
            <span className="sr-only">Close search</span>
          </button>
        </div>
        {results.length > 0 ? (
          <ul id={listId} className={styles.list} role="listbox" aria-label="Results">
            {results.map((r, n) => (
              // Options are not focusable in the combobox pattern: the input handles the keys.
              // eslint-disable-next-line jsx-a11y/click-events-have-key-events
              <li
                key={r.id}
                id={optionId(n)}
                role="option"
                aria-selected={n === active}
                className={styles.option}
                onMouseDown={(e) => e.preventDefault()}
                onClick={() => go(r)}
              >
                {r.title}
                <small>{r.kind}</small>
              </li>
            ))}
          </ul>
        ) : (
          pending === 0 && <p className={styles.empty}>Nothing matches.</p>
        )}
        <p className="sr-only" role="status" aria-live="polite">
          {results.length > 0 ? `${results.length} results` : pending > 0 ? 'Searching' : 'No results'}
        </p>
      </div>
    </div>
  );
}
