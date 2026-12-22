'use client';

import { useSyncExternalStore } from 'react';
import { usePalette } from './PaletteProvider';
import styles from './TitleBar.module.css';

const noop = () => () => {};
const isApple = () => /Mac|iPhone|iPad/.test(navigator.platform);

/** The Search pill. Shows the shortcut that fits the platform once mounted (Ctrl K on the server). */
export function PaletteButton({ variant = 'pill' }: { variant?: 'pill' | 'link' }) {
  const { open, prefetch } = usePalette();
  const apple = useSyncExternalStore(noop, isApple, () => false);
  return (
    <button
      type="button"
      className={variant === 'pill' ? styles.pill : styles.linkButton}
      aria-label="Search pages"
      aria-keyshortcuts="Control+K Meta+K /"
      onClick={open}
      onPointerEnter={prefetch}
      onFocus={prefetch}
    >
      <svg className={styles.icon} viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" focusable="false">
        <circle cx="7" cy="7" r="4.5" fill="none" stroke="currentColor" strokeWidth="1.5" />
        <path d="m10.5 10.5 3.5 3.5" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" />
      </svg>
      <span className={styles.lbl}>Search</span>
      {variant === 'pill' && <kbd>{apple ? '⌘K' : 'Ctrl K'}</kbd>}
    </button>
  );
}
