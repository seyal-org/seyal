// Client side of the theme and motion preferences. The <head> script (site/prefs-script.ts) has already
// put the stored values on <html data-theme data-motion> before first paint; this module reads that
// state back, changes it, persists it and tells subscribers. The attributes are the single source.
import { LEGACY_MOTION_KEY, MOTION_KEY, THEME_COLORS, THEME_KEY } from '@site/prefs-script.ts';

export type Theme = 'dark' | 'light';
export type Motion = 'on' | 'off';

const listeners = new Set<() => void>();
const emit = () => listeners.forEach((l) => l());

export function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export const readTheme = (): Theme => (document.documentElement.dataset.theme === 'light' ? 'light' : 'dark');
export const readMotion = (): Motion => (document.documentElement.dataset.motion === 'off' ? 'off' : 'on');

function persist(key: string, value: string) {
  try {
    localStorage.setItem(key, value);
  } catch {
    // Storage can be blocked; the preference then lasts for this page view only.
  }
}

export function setTheme(theme: Theme): void {
  document.documentElement.dataset.theme = theme;
  document.querySelector('meta[name=theme-color]')?.setAttribute('content', THEME_COLORS[theme]);
  persist(THEME_KEY, theme);
  emit();
}

export function setMotion(motion: Motion): void {
  document.documentElement.dataset.motion = motion;
  persist(MOTION_KEY, motion);
  emit();
}

function hasStoredMotion(): boolean {
  try {
    const v = localStorage.getItem(MOTION_KEY) ?? localStorage.getItem(LEGACY_MOTION_KEY);
    return v === 'on' || v === 'off';
  } catch {
    return false;
  }
}

/** Follow the OS reduced-motion setting while the visitor has not chosen. Returns the cleanup. */
export function followSystemMotion(): () => void {
  const query = matchMedia('(prefers-reduced-motion: reduce)');
  const onChange = () => {
    if (hasStoredMotion()) return;
    document.documentElement.dataset.motion = query.matches ? 'off' : 'on';
    emit();
  };
  query.addEventListener('change', onChange);
  return () => query.removeEventListener('change', onChange);
}
