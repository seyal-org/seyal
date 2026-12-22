'use client';

import { MotionConfig } from 'motion/react';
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
 * `data-motion` attribute in CSS) instead of probing the OS themselves. Animations built with
 * `motion/react` are switched by MotionConfig: motion off means reduced, motion on means as designed.
 */
export function PrefsProvider({ children }: { children: ReactNode }) {
  const theme = useSyncExternalStore(subscribe, readTheme, () => 'dark' as const);
  const motion = useSyncExternalStore(subscribe, readMotion, () => 'on' as const);
  useEffect(() => followSystemMotion(), []);
  const value = useMemo<Prefs>(() => ({ theme, motion, setTheme, setMotion }), [theme, motion]);
  return (
    <PrefsContext.Provider value={value}>
      <MotionConfig reducedMotion={motion === 'off' ? 'always' : 'never'}>{children}</MotionConfig>
    </PrefsContext.Provider>
  );
}

export function usePrefs(): Prefs {
  const value = useContext(PrefsContext);
  if (!value) throw new Error('usePrefs must be used inside <PrefsProvider>');
  return value;
}
