import { afterEach, describe, expect, it, vi } from 'vitest';
import { scramble } from '@/components/scenes/stages/scramble';

// The demos run scramble() inside an aria-live region. These tests pin the accessibility contract:
// the random intermediate frames must be hidden from assistive technology, and only the settled text
// is exposed, so a screen reader hears one stable string instead of scramble noise.

afterEach(() => {
  vi.restoreAllMocks();
  document.documentElement.removeAttribute('data-motion');
});

function liveEl(): HTMLElement {
  const el = document.createElement('div');
  el.setAttribute('aria-live', 'polite');
  return el;
}

describe('scramble accessibility', () => {
  it('with motion off sets the final text at once and never hides it from assistive tech', () => {
    document.documentElement.dataset.motion = 'off';
    const el = liveEl();
    scramble(el, 'ready');
    expect(el.textContent).toBe('ready');
    expect(el.hasAttribute('aria-hidden')).toBe(false);
  });

  it('hides the element while scrambling so the live region does not announce random letters', () => {
    document.documentElement.dataset.motion = 'on';
    const frame: { cb: FrameRequestCallback | null } = { cb: null };
    vi.stubGlobal('requestAnimationFrame', (fn: FrameRequestCallback) => {
      frame.cb = fn;
      return 1;
    });
    vi.stubGlobal('cancelAnimationFrame', () => undefined);
    vi.spyOn(performance, 'now').mockReturnValue(0);

    const el = liveEl();
    const stop = scramble(el, 'ready', 320);
    // Hidden immediately, before any frame runs.
    expect(el.getAttribute('aria-hidden')).toBe('true');

    // A mid-animation frame stays hidden while it churns through characters.
    frame.cb?.(100);
    expect(el.getAttribute('aria-hidden')).toBe('true');
    expect(el.textContent).toHaveLength('ready'.length);

    // The final frame reveals the element and leaves the settled text in place for announcement.
    frame.cb?.(1000);
    expect(el.hasAttribute('aria-hidden')).toBe(false);
    expect(el.textContent).toBe('ready');
    stop();
  });

  it('restores the last stable text on early cancel', () => {
    document.documentElement.dataset.motion = 'on';
    const frame: { cb: FrameRequestCallback | null } = { cb: null };
    vi.stubGlobal('requestAnimationFrame', (fn: FrameRequestCallback) => {
      frame.cb = fn;
      return 1;
    });
    vi.stubGlobal('cancelAnimationFrame', () => undefined);
    vi.spyOn(performance, 'now').mockReturnValue(0);

    const el = liveEl();
    el.textContent = 'waiting';
    const stop = scramble(el, 'ready', 320);
    frame.cb?.(100);
    expect(el.getAttribute('aria-hidden')).toBe('true');
    expect(el.textContent).toHaveLength('ready'.length);
    stop();
    expect(el.hasAttribute('aria-hidden')).toBe(false);
    expect(el.textContent).toBe('waiting');
  });
});
