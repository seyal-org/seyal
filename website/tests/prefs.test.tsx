import { act, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { PaletteProvider } from '@/components/chrome/PaletteProvider';
import { PrefsProvider, usePrefs } from '@/components/chrome/PrefsProvider';
import { MotionToggle, ThemeToggle } from '@/components/chrome/Toggles';
import { MOTION_KEY, PREFS_SCRIPT, THEME_COLORS, THEME_KEY } from '@site/prefs-script.ts';
import { scriptHash, inlineScriptHashes } from '@site/emit.ts';

const html = document.documentElement;

function runHeadScript(reducedMotion = false) {
  const original = window.matchMedia;
  window.matchMedia = ((q: string) => ({ matches: reducedMotion && q.includes('reduce') })) as typeof window.matchMedia;
  try {
    new Function(PREFS_SCRIPT)();
  } finally {
    window.matchMedia = original;
  }
}

beforeEach(() => {
  localStorage.clear();
  delete html.dataset.theme;
  delete html.dataset.motion;
  document.head.innerHTML = '<meta name="theme-color" content="#17181b">';
});
afterEach(() => localStorage.clear());

describe('head script (no flash)', () => {
  it('defaults to dark with motion on', () => {
    runHeadScript();
    expect(html.dataset.theme).toBe('dark');
    expect(html.dataset.motion).toBe('on');
  });

  it('applies stored light theme and theme-color before React runs', () => {
    localStorage.setItem(THEME_KEY, 'light');
    runHeadScript();
    expect(html.dataset.theme).toBe('light');
    expect(document.querySelector('meta[name=theme-color]')?.getAttribute('content')).toBe(THEME_COLORS.light);
  });

  it('follows the OS reduced-motion setting only when nothing is stored', () => {
    runHeadScript(true);
    expect(html.dataset.motion).toBe('off');
    localStorage.setItem(MOTION_KEY, 'on');
    runHeadScript(true);
    expect(html.dataset.motion).toBe('on');
    localStorage.setItem(MOTION_KEY, 'off');
    runHeadScript(false);
    expect(html.dataset.motion).toBe('off');
  });

  it('reads the mockup key as a fallback and ignores junk values', () => {
    localStorage.setItem('seyal.v7.motion', 'off');
    runHeadScript();
    expect(html.dataset.motion).toBe('off');
    localStorage.clear();
    localStorage.setItem(THEME_KEY, 'purple');
    localStorage.setItem(MOTION_KEY, 'maybe');
    runHeadScript();
    expect(html.dataset.theme).toBe('dark');
    expect(html.dataset.motion).toBe('on');
  });

  it('survives storage that throws', () => {
    const spy = Object.getOwnPropertyDescriptor(window, 'localStorage');
    Object.defineProperty(window, 'localStorage', {
      configurable: true,
      get() {
        throw new Error('blocked');
      },
    });
    try {
      runHeadScript();
      expect(html.dataset.theme).toBe('dark');
    } finally {
      if (spy) Object.defineProperty(window, 'localStorage', spy);
    }
  });

  it('is an inline script the CSP emitter hashes', () => {
    expect(inlineScriptHashes(`<script>${PREFS_SCRIPT}</script>`)).toEqual([scriptHash(PREFS_SCRIPT)]);
    expect(PREFS_SCRIPT).not.toMatch(/<\/script/i);
  });
});

function Probe() {
  const p = usePrefs();
  return <output data-testid="probe">{`${p.theme}/${p.motion}`}</output>;
}

function setup() {
  render(
    <PrefsProvider>
      <PaletteProvider>
        <ThemeToggle />
        <MotionToggle />
        <Probe />
      </PaletteProvider>
    </PrefsProvider>,
  );
}

describe('toggles', () => {
  it('switch theme, set the data attribute, persist and expose pressed state', () => {
    runHeadScript();
    setup();
    const light = screen.getByRole('button', { name: 'Light theme' });
    expect(light).toHaveAttribute('aria-pressed', 'false');
    fireEvent.click(light);
    expect(html.dataset.theme).toBe('light');
    expect(localStorage.getItem(THEME_KEY)).toBe('light');
    expect(light).toHaveAttribute('aria-pressed', 'true');
    expect(screen.getByTestId('probe')).toHaveTextContent('light/on');
    fireEvent.click(light);
    expect(html.dataset.theme).toBe('dark');
    expect(localStorage.getItem(THEME_KEY)).toBe('dark');
  });

  it('switch motion in both directions and override the OS setting', () => {
    runHeadScript(true);
    setup();
    const motion = screen.getByRole('button', { name: 'Motion' });
    expect(motion).toHaveAttribute('aria-pressed', 'false');
    fireEvent.click(motion);
    expect(html.dataset.motion).toBe('on');
    expect(localStorage.getItem(MOTION_KEY)).toBe('on');
    fireEvent.click(motion);
    expect(html.dataset.motion).toBe('off');
    expect(localStorage.getItem(MOTION_KEY)).toBe('off');
  });

  it('keeps working when storage rejects writes', () => {
    runHeadScript();
    setup();
    const original = Storage.prototype.setItem;
    Storage.prototype.setItem = () => {
      throw new Error('quota');
    };
    try {
      act(() => fireEvent.click(screen.getByRole('button', { name: 'Light theme' })));
      expect(html.dataset.theme).toBe('light');
    } finally {
      Storage.prototype.setItem = original;
    }
  });
});
