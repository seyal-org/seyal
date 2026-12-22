'use client';

import { useSyncExternalStore } from 'react';
import { OPT_OUT_KEY } from '@site/analytics/signals.ts';
import styles from './page.module.css';

const listeners = new Set<() => void>();
const subscribe = (l: () => void) => {
  listeners.add(l);
  addEventListener('storage', l);
  return () => {
    listeners.delete(l);
    removeEventListener('storage', l);
  };
};
const read = () => {
  try {
    return localStorage.getItem(OPT_OUT_KEY) === 'off';
  } catch {
    return false;
  }
};

/**
 * "Don't count my visits": stores `seyal.analytics=off` (and removes the key again when switched back).
 * The analytics runtime reads it before every send. It is a preference, not an identifier.
 */
export function CountToggle() {
  const off = useSyncExternalStore(subscribe, read, () => false);
  return (
    <button
      type="button"
      role="switch"
      aria-checked={off}
      className={styles.toggle}
      onClick={() => {
        try {
          if (off) localStorage.removeItem(OPT_OUT_KEY);
          else localStorage.setItem(OPT_OUT_KEY, 'off');
        } catch {
          // Storage is blocked: nothing can be saved, and nothing is stored for counting either.
        }
        listeners.forEach((l) => l());
      }}
    >
      <span className={styles.track} aria-hidden="true">
        <span className={styles.knob} />
      </span>
      Don&apos;t count my visits
    </button>
  );
}
