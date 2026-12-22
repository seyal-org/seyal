'use client';

import { useCallback, useEffect, useRef, useState } from 'react';
import { isTypingTarget } from '../chrome/PaletteProvider';
import styles from './docs.module.css';

type Props = {
  /** Path of the Markdown twin including the base path, e.g. /seyal/raw/start/install.md */
  readonly rawPath: string;
  /** Absolute URL of the twin, used in the prompt for an agent. */
  readonly rawUrl: string;
  readonly title: string;
};

/**
 * "Copy as Markdown" fetches the page's Markdown twin and copies it. "Copy for your agent" copies a short
 * prompt that names the twin's URL. Nothing is sent anywhere: the twin is a file on this site.
 */
export function CopyActions({ rawPath, rawUrl, title }: Props) {
  const [message, setMessage] = useState('');
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const say = useCallback((text: string) => {
    setMessage(text);
    clearTimeout(timer.current);
    timer.current = setTimeout(() => setMessage(''), 4000);
  }, []);

  const copyMarkdown = useCallback(async () => {
    try {
      const res = await fetch(rawPath);
      if (!res.ok) throw new Error(String(res.status));
      await navigator.clipboard.writeText(await res.text());
      say('Markdown copied.');
    } catch {
      say('Could not copy. Open the Markdown link instead.');
    }
  }, [rawPath, say]);

  const copyPrompt = useCallback(async () => {
    try {
      await navigator.clipboard.writeText(`Read ${rawUrl} and help me with "${title}". Ask before installing anything.`);
      say('Prompt copied.');
    } catch {
      say('Could not copy.');
    }
  }, [rawUrl, title, say]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.altKey && e.shiftKey && !e.ctrlKey && !e.metaKey && e.code === 'KeyM' && !isTypingTarget(e.target)) {
        e.preventDefault();
        void copyMarkdown();
      }
    };
    addEventListener('keydown', onKey);
    return () => removeEventListener('keydown', onKey);
  }, [copyMarkdown]);

  return (
    <div className={styles.actions}>
      <button type="button" className={styles.btn} onClick={() => void copyMarkdown()} aria-keyshortcuts="Alt+Shift+M">
        Copy as Markdown
      </button>
      <button type="button" className={styles.btn} onClick={() => void copyPrompt()}>
        Copy for your agent
      </button>
      <a className={styles.btn} href={rawPath} type="text/markdown">
        View Markdown
      </a>
      <span className={styles.status} role="status" aria-live="polite">
        {message}
      </span>
    </div>
  );
}
