import { act, render } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const path = vi.hoisted(() => ({ current: '/' }));
const boot = vi.hoisted(() => ({ start: vi.fn(), navigate: vi.fn() }));
vi.mock('next/navigation', () => ({ usePathname: () => path.current }));
vi.mock('@site/analytics/boot.ts', () => boot);

const config = { provider: 'console', vitalsSample: 0 } as const;
const flush = () => act(async () => {});

let AnalyticsTrigger: typeof import('@/components/chrome/AnalyticsTrigger').AnalyticsTrigger;

beforeEach(async () => {
  // The component keeps a module-level 'loaded' flag; every test starts from a fresh module.
  vi.resetModules();
  ({ AnalyticsTrigger } = await import('@/components/chrome/AnalyticsTrigger'));
  vi.useFakeTimers();
  path.current = '/';
  boot.start.mockClear();
  boot.navigate.mockClear();
});
afterEach(() => vi.useRealTimers());

describe('AnalyticsTrigger', () => {
  it('renders nothing and loads nothing before the idle time (no requestIdleCallback: 500 ms)', async () => {
    const view = render(<AnalyticsTrigger config={config} />);
    expect(view.container.innerHTML).toBe('');
    await act(async () => void vi.advanceTimersByTime(499));
    expect(boot.start).not.toHaveBeenCalled();
    await act(async () => void vi.advanceTimersByTime(1));
    await flush();
    expect(boot.start).toHaveBeenCalledWith(config, { href: location.href, referrer: document.referrer });
    view.unmount();
  });

  it('uses requestIdleCallback when the browser has it', async () => {
    const ric = vi.fn((cb: () => void) => {
      cb();
      return 1;
    });
    vi.stubGlobal('requestIdleCallback', ric);
    vi.stubGlobal('cancelIdleCallback', vi.fn());
    const view = render(<AnalyticsTrigger config={config} />);
    await flush();
    expect(ric).toHaveBeenCalledWith(expect.any(Function), { timeout: 2000 });
    expect(boot.start).toHaveBeenCalledTimes(1);
    view.unmount();
    vi.unstubAllGlobals();
    // 'requestIdleCallback' in window stays true after unstub only if it was defined; make sure later tests see none.
    delete (window as unknown as Record<string, unknown>).requestIdleCallback;
  });

  it('loads on the first key or press, before the timer', async () => {
    const view = render(<AnalyticsTrigger config={config} />);
    await act(async () => void window.dispatchEvent(new Event('keydown')));
    await flush();
    expect(boot.start).toHaveBeenCalledTimes(1);
    view.unmount();
  });

  it('tells the runtime about navigations only after it was loaded', async () => {
    const view = render(<AnalyticsTrigger config={config} />);
    path.current = '/before-load/';
    view.rerender(<AnalyticsTrigger config={config} />);
    await flush();
    expect(boot.navigate).not.toHaveBeenCalled();
    await act(async () => void vi.advanceTimersByTime(500));
    await flush();
    path.current = '/after-load/';
    view.rerender(<AnalyticsTrigger config={config} />);
    await flush();
    expect(boot.navigate).toHaveBeenCalledTimes(1);
    view.unmount();
  });

  it('removes its listeners and timer when unmounted before loading', async () => {
    const view = render(<AnalyticsTrigger config={config} />);
    view.unmount();
    await act(async () => void vi.advanceTimersByTime(5000));
    window.dispatchEvent(new Event('pointerdown'));
    await flush();
    expect(boot.start).not.toHaveBeenCalled();
  });
});
