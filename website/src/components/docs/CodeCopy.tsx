'use client';

import { useEffect } from 'react';
import styles from './docs.module.css';

/**
 * A Copy button on every code block of a docs page, for the person who is about to paste it into a shell. The blocks are
 * plain HTML from the Markdown pipeline, so the buttons are added here; without script the blocks are still selectable.
 * Nothing leaves the page: the text goes to the clipboard and the button says so for a moment.
 */
export function CodeCopy() {
  useEffect(() => {
    const made: Array<{ wrap: HTMLElement; pre: HTMLElement }> = [];
    for (const pre of document.querySelectorAll<HTMLElement>('article pre')) {
      if (pre.parentElement?.classList.contains(styles.codeWrap ?? '')) continue;
      const wrap = document.createElement('div');
      wrap.className = styles.codeWrap ?? '';
      pre.replaceWith(wrap);
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = styles.codeCopy ?? '';
      btn.textContent = 'Copy';
      btn.setAttribute('aria-label', 'Copy this code');
      let timer = 0;
      btn.addEventListener('click', () => {
        const text = (pre.querySelector('code') ?? pre).textContent ?? '';
        void navigator.clipboard.writeText(text.replace(/\n$/, '')).then(
          () => {
            btn.textContent = 'Copied';
            clearTimeout(timer);
            timer = window.setTimeout(() => (btn.textContent = 'Copy'), 1500);
          },
          () => {
            btn.textContent = 'Press Cmd+C';
            clearTimeout(timer);
            timer = window.setTimeout(() => (btn.textContent = 'Copy'), 2500);
          },
        );
      });
      wrap.append(pre, btn);
      made.push({ wrap, pre });
    }
    return () => {
      for (const { wrap, pre } of made) {
        wrap.replaceWith(pre);
      }
    };
  }, []);
  return null;
}
