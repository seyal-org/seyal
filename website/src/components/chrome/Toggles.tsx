'use client';

import { usePrefs } from './PrefsProvider';
import styles from './TitleBar.module.css';

/** Light theme switch. Pressed means light; the name never changes, so assistive tech announces the state. */
export function ThemeToggle() {
  const { theme, setTheme } = usePrefs();
  return (
    <button
      type="button"
      className={styles.toggle}
      aria-pressed={theme === 'light'}
      aria-label="Light theme"
      onClick={() => setTheme(theme === 'light' ? 'dark' : 'light')}
    >
      <svg className={styles.icon} viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" focusable="false">
        <circle cx="8" cy="8" r="3" fill="none" stroke="currentColor" strokeWidth="1.5" />
        <path d="M8 1.5v1.8M8 12.7v1.8M1.5 8h1.8M12.7 8h1.8M3.4 3.4l1.3 1.3M11.3 11.3l1.3 1.3M3.4 12.6l1.3-1.3M11.3 4.7l1.3-1.3" stroke="currentColor" strokeWidth="1.3" strokeLinecap="round" />
      </svg>
      <span className={styles.lbl}>Light</span>
    </button>
  );
}

/** Motion switch. Pressed means motion is on; the choice overrides the OS setting in both directions. */
export function MotionToggle() {
  const { motion, setMotion } = usePrefs();
  return (
    <button
      type="button"
      className={styles.toggle}
      aria-pressed={motion === 'on'}
      aria-label="Motion"
      onClick={() => setMotion(motion === 'on' ? 'off' : 'on')}
    >
      <svg className={styles.icon} viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" focusable="false">
        <path d="M2 8h3l2-5 2 10 2-5h3" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" />
      </svg>
      <span className={styles.lbl}>Motion</span>
    </button>
  );
}
