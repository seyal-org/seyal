import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import Home from '@/app/page';
import { PrefsProvider } from '@/components/chrome/PrefsProvider';
import { HOME_SECTIONS } from '@/components/home/sections';

function renderHome() {
  return render(
    <PrefsProvider>
      <Home />
    </PrefsProvider>,
  );
}

const flapWords = (row: Element) =>
  [...row.querySelectorAll('[data-fl] .t b')]
    .map((b) => b.textContent || ' ')
    .join('')
    .trim();

describe('Home sections (server-rendered content)', () => {
  it('lists the sections in order with the anchors the hero links to', () => {
    expect(HOME_SECTIONS.map((s) => s.id)).toEqual(['compare', 'needs-you', 'real-app']);
    const { container } = renderHome();
    const ids = [...container.querySelectorAll('main section[id], section[id]')].map((s) => s.id);
    expect(ids).toEqual(['compare', 'needs-you', 'real-app']);
  });

  it('keeps one h1 and one h2 per section, each labelling its landmark', () => {
    const { container } = renderHome();
    expect(screen.getAllByRole('heading', { level: 1 })).toHaveLength(1);
    const h2 = screen.getAllByRole('heading', { level: 2 }).map((h) => h.textContent);
    expect(h2).toEqual(['Same work. Different terminal.', 'Know which one needs you.', 'The real app.']);
    for (const id of ['compare', 'needs-you', 'real-app']) {
      const s = container.querySelector(`#${id}`)!;
      expect(screen.getByRole('region', { name: s.querySelector('h2')!.textContent! })).toBe(s);
    }
  });

  it('puts no inline style attribute in the server-rendered markup (CSP style-src self)', () => {
    const html = renderToStaticMarkup(
      <PrefsProvider>
        <Home />
      </PrefsProvider>,
    );
    expect(html.length).toBeGreaterThan(5000);
    expect(html).not.toMatch(/\sstyle=/i);
  });

  it('avoids banned words, unmeasured adjectives and product or persona names', () => {
    const { container } = renderHome();
    const text = container.textContent ?? '';
    expect(text).not.toMatch(
      /\b(fast|lightweight|blazing|seamless|powerful|robust|effortless|magic|simply|just works|world-class)\b/i,
    );
    expect(text).not.toMatch(/\b(claude|codex|gemini|copilot|tmux|iterm|warp|kitty|alacritty|ghostty|wezterm)\b/i);
    expect(text).not.toMatch(/\b\d{2,}\s*(ms|fps|x|%)/i);
  });

  it('compare: both panes are real content, the slider is labelled, the caption names the commit', () => {
    renderHome();
    const compare = document.getElementById('compare')!;
    expect(within(compare).getByRole('group', { name: /Before: a plain single-pane terminal/ })).toBeInTheDocument();
    expect(within(compare).getByText(/make build/)).toBeInTheDocument();
    expect(within(compare).getByRole('img', { name: /Seyal on macOS/ })).toBeInTheDocument();
    expect(within(compare).getByRole('slider')).toHaveAccessibleName(/Before and after divider/);
    expect(compare.textContent).toMatch(/Synthetic sample, development build, commit [0-9a-f]{9}\./);
  });

  it('compare: Before is a generic terminal (no product name)', () => {
    renderHome();
    const pane = screen.getByRole('group', { name: /Before: a plain single-pane terminal/ });
    expect(pane.textContent).not.toMatch(/seyal/i);
  });

  it('real app: sized lazy images with alt text and a commit caption each', () => {
    renderHome();
    const section = document.getElementById('real-app')!;
    const imgs = section.querySelectorAll('img');
    expect(imgs.length).toBeGreaterThanOrEqual(2);
    for (const img of imgs) {
      expect(img).toHaveAttribute('width', '1920');
      expect(img).toHaveAttribute('height', '1080');
      expect(img).toHaveAttribute('loading', 'lazy');
      expect(img.getAttribute('alt')!.length).toBeGreaterThan(40);
      expect(img.getAttribute('srcset')!.split(', ')).toHaveLength(3);
    }
    expect(section.querySelectorAll('picture source[type="image/avif"]').length).toBe(imgs.length);
    const captions = [...section.querySelectorAll('figcaption')].map((c) => c.textContent);
    expect(captions).toHaveLength(imgs.length);
    for (const c of captions) expect(c).toMatch(/Synthetic sample, development build, commit [0-9a-f]{9}\./);
  });
});

describe('needs-you board', () => {
  it('renders every row in its final state: real text for assistive tech, aria-hidden flaps, one amber row', () => {
    renderHome();
    const rows = [...document.querySelectorAll('#needs-you [data-row]')];
    expect(rows).toHaveLength(5);
    const needs = rows.filter((r) => r.getAttribute('data-state') === 'needs');
    expect(needs).toHaveLength(1);
    const deploy = rows.find((r) => r.getAttribute('data-row') === 'deploy')!;
    expect(within(deploy as HTMLElement).getByText('Needs input', { selector: '.sr-only' })).toBeInTheDocument();
    expect(flapWords(deploy)).toBe('Needs input');
    expect(deploy.querySelector('[data-fl]')!.closest('[aria-hidden="true"]')).not.toBeNull();
    expect(flapWords(rows.find((r) => r.getAttribute('data-row') === 'tests')!)).toBe('Succeeded');
    expect(document.getElementById('needs-you')!.textContent).toMatch(/Sample, not live/);
    expect(screen.getAllByText('⌘J', { selector: 'kbd' })).toHaveLength(2);
    expect(screen.getByRole('link', { name: 'Preview' })).toBeInTheDocument();
  });
});

describe('needs-you board playback', () => {
  type Cb = (e: { isIntersecting: boolean }[]) => void;
  let fire: Cb | undefined;
  beforeEach(() => {
    vi.useFakeTimers();
    class IO {
      constructor(cb: Cb) {
        fire = cb;
      }
      observe() {}
      disconnect() {}
      unobserve() {}
    }
    vi.stubGlobal('IntersectionObserver', IO);
  });
  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
    document.documentElement.dataset.motion = 'on';
    fire = undefined;
  });

  const row = (id: string) => document.querySelector(`[data-row="${id}"]`) as HTMLElement;

  it('waits off-screen in the starting state, plays once when seen, announces the final state, and replays on request', async () => {
    renderHome();
    // Not yet seen: starting state, nothing outlined.
    expect(flapWords(row('deploy'))).toBe('Working');
    expect(row('deploy').dataset.state).toBe('working');
    expect(screen.getByRole('button', { name: 'Replay sample' })).toBeEnabled();

    await act(async () => {
      fire?.([{ isIntersecting: true }]);
      await vi.advanceTimersByTimeAsync(10_000);
    });
    expect(flapWords(row('deploy'))).toBe('Needs input');
    expect(flapWords(row('tests'))).toBe('Succeeded');
    expect(flapWords(row('build'))).toBe('Working');
    expect(row('deploy').dataset.state).toBe('needs');
    expect(screen.getByRole('status')).toHaveTextContent('deploy: Needs input');
    expect(screen.getByRole('status')).toHaveTextContent('tests: Succeeded');
    expect(screen.getByRole('button', { name: 'Replay sample' })).toBeEnabled();

    // Seeing it again does not replay; the button does.
    act(() => fire?.([{ isIntersecting: true }]));
    expect(flapWords(row('deploy'))).toBe('Needs input');
    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: 'Replay sample' }));
    });
    expect(flapWords(row('deploy'))).toBe('Working');
    expect(screen.getByRole('button', { name: 'Replay sample' })).toBeDisabled();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10_000);
    });
    expect(flapWords(row('deploy'))).toBe('Needs input');
    expect(row('tests').dataset.state).toBe('done');
  });

  it('with motion off the final state is there at once and never changes', async () => {
    document.documentElement.dataset.motion = 'off';
    renderHome();
    expect(flapWords(row('deploy'))).toBe('Needs input');
    expect(row('deploy').dataset.state).toBe('needs');
    await act(async () => {
      fire?.([{ isIntersecting: true }]);
      await vi.advanceTimersByTimeAsync(10_000);
    });
    expect(flapWords(row('deploy'))).toBe('Needs input');
    expect(flapWords(row('tests'))).toBe('Succeeded');
    expect(screen.getByRole('status')).toHaveTextContent('');
  });
});
