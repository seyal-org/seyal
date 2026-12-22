'use client';

import { createContext, useContext, useEffect, useMemo, useSyncExternalStore, type ReactNode } from 'react';
import {
  followSystemMotion,
  readMotion,
  readTheme,
  setMotion,
  setTheme,
  subscribe,
  type Motion,
  type Theme,
} from '@/lib/prefs';

export type Prefs = {
  readonly theme: Theme;
  readonly motion: Motion;
  readonly setTheme: (t: Theme) => void;
  readonly setMotion: (m: Motion) => void;
};

const PrefsContext = createContext<Prefs | null>(null);

/**
 * Theme and motion preferences for every client island. Later slices read `motion` (or the
 * `data-motion` attribute in CSS) instead of probing the OS themselves. No animation library is loaded: scenes animate
 * with CSS and requestAnimationFrame and read `motion` themselves (a `MotionConfig` wrapper was removed in slice 10 because
 * nothing used the `motion` package, and it cost shared bytes on every route).
 */
export function PrefsProvider({ children }: { children: ReactNode }) {
  const theme = useSyncExternalStore(subscribe, readTheme, () => 'dark' as const);
  const motion = useSyncExternalStore(subscribe, readMotion, () => 'on' as const);
  useEffect(() => followSystemMotion(), []);
  const value = useMemo<Prefs>(() => ({ theme, motion, setTheme, setMotion }), [theme, motion]);
  return (
    <PrefsContext.Provider value={value}>{children}</PrefsContext.Provider>
  );
}

export function usePrefs(): Prefs {
  const value = useContext(PrefsContext);
  if (!value) throw new Error('usePrefs must be used inside <PrefsProvider>');
  return value;
}
