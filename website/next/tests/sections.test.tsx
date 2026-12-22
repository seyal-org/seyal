import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import Home from '@/app/page';
import { PrefsProvider } from '@/components/chrome/PrefsProvider';
import { deniedHashes, loadDenylist } from '@site/denylist.ts';
import { ClaimChip } from '@/components/ClaimChip';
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
    expect(HOME_SECTIONS.map((s) => s.id)).toEqual(['compare', 'needs-you', 'real-app', 'how', 'actions', 'follow']);
    const { container } = renderHome();
    const ids = [...container.querySelectorAll('main section[id], section[id]')].map((s) => s.id);
    expect(ids).toEqual(['compare', 'needs-you', 'real-app', 'how', 'actions', 'follow']);
  });

  it('keeps one h1 and one h2 per section, each labelling its landmark', () => {
    const { container } = renderHome();
    expect(screen.getAllByRole('heading', { level: 1 })).toHaveLength(1);
    const h2 = screen.getAllByRole('heading', { level: 2 }).map((h) => h.textContent);
    expect(h2).toEqual([
      'Same work. Different terminal.',
      'Know which one needs you.',
      'The real app.',
      'Close the window. Your work keeps going.',
      'Everything is an action. Script anything.',
      'Seyal is in preview.',
    ]);
    for (const id of ['compare', 'needs-you', 'real-app', 'how', 'actions', 'follow']) {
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
    expect(deniedHashes(text, loadDenylist())).toEqual([]);
    expect(text).not.toMatch(/\b\d{2,}\s*(ms|fps|x|%)/i);
  });

  it('compare: both panes are real content, the slider is labelled, the caption names the commit', () => {
    renderHome();
    const compare = document.getElementById('compare')!;
    expect(within(compare).getByRole('group', { name: /Before: a plain single-pane terminal/ })).toBeInTheDocument();
    expect(within(compare).getByText(/make build/)).toBeInTheDocument();
    expect(within(compare).getByRole('img', { name: /Seyal on macOS/ })).toBeInTheDocument();
    expect(within(compare).getByRole('slider')).toHaveAccessibleName(/Before and after divider/);
    expect(within(compare).getByRole('img', { name: /Seyal on macOS/ })).toHaveAccessibleName(
      /deploy \(Needs input\), editor \(Working\) and tests \(Succeeded\)/,
    );
    expect(compare.textContent).toMatch(
      /Synthetic sample from a development build, rendered offscreen by the scene runner\. Added to the repository in [0-9a-f]{9}\./,
    );
    expect(compare.textContent).not.toMatch(/retouch/i);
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
    for (const c of captions) {
      expect(c).toMatch(
        /Synthetic sample from a development build, rendered offscreen by the scene runner\. Added to the repository in [0-9a-f]{9}\./,
      );
      expect(c).not.toMatch(/retouch/i);
    }
  });
});

describe('closing view, actions and follow sections', () => {
  it('how: plain words, what survives and what does not, and says it is a diagram', () => {
    renderHome();
    const how = document.getElementById('how')!;
    const text = how.textContent ?? '';
    expect(text).toMatch(/A diagram, not a live view/);
    expect(text).toMatch(/Close the window:.*shells keep running in the background service/);
    expect(text).toMatch(/Close the window:.*quit\.behavior = "ask".*development branch|development branch.*quit\.behavior = "ask"/);
    expect(text).toMatch(/Close a pane:.*10 seconds by default.*mux\.undo_close_secs.*Cmd\+Shift\+T/);
    expect(text).not.toMatch(/Close a pane and confirm/);
    expect(text).toMatch(/--local.*shells end when it closes/);
    expect(text).toMatch(/Quit Seyal and End All Shells/);
    expect(text).toMatch(/Restart the service or the Mac:.*fresh shells/);
    expect(text).not.toMatch(/scrollback|handoff|seyald|socket/i);
    expect(within(how).getByText(/Title bar, tabs, panes, side panel/)).toBeInTheDocument();
    expect(how.querySelectorAll('ol li')).toHaveLength(3);
    expect(how.querySelectorAll('h3').length).toBeGreaterThanOrEqual(4);
    expect(text).toMatch(/Synthetic sample from a development build/);
  });

  it('actions: names the doors and the command as text, labels the sample, links the CLI reference', () => {
    renderHome();
    const a = document.getElementById('actions')!;
    const text = a.textContent ?? '';
    expect(text).toMatch(/design rule, not a promise about each build/);
    for (const s of ['palette', 'seyalctl', 'MCP', 'action registry', 'seyalctl actions.list', 'agent.explain', 'seyal --ctl actions.list']) {
      expect(text, s).toContain(s);
    }
    expect(text).toMatch(/A sample, not a live session/);
    expect(within(a).getByRole('link', { name: 'Read the CLI reference' })).toHaveAttribute('href', expect.stringMatching(/^\/docs\/reference\/cli\/?$/));
    expect(a.querySelector('canvas')).toBeNull(); // made by the lazy chunk, aria-hidden, fresh for every start
  });

  it('follow: no public release, so follow and read, with no install command', () => {
    renderHome();
    const f = document.getElementById('follow')!;
    expect(f.textContent).toMatch(/There is no public release yet/);
    expect(within(f).getByRole('link', { name: 'Watch releases on GitHub' })).toHaveAttribute('href', expect.stringMatching(/\/releases$/));
    expect(within(f).getByRole('link', { name: 'Read the docs' })).toHaveAttribute('href', expect.stringMatching(/^\/docs\/?$/));
    expect(within(f).getByRole('link', { name: 'Download' })).toHaveAttribute('href', expect.stringMatching(/^\/download\/?$/));
    expect(f.textContent).not.toMatch(/brew|install\b.*seyal|\.zip|\.dmg/i);
  });
});

describe('needs-you section copy and chips', () => {
  it('does not claim a status for builds, tests or logs, and carries the observed and claimed qualifier', () => {
    renderHome();
    const text = document.getElementById('needs-you')!.textContent ?? '';
    expect(text).toMatch(/observed/);
    expect(text).toMatch(/claimed/);
    expect(text).toMatch(/Other programs are listed as running, without a status/);
    expect(text).toMatch(/activity\.ignore/);
    expect(text).toMatch(/2 seconds/);
    expect(text).not.toMatch(/everything you run/i);
    expect(text).not.toMatch(/any command/i);
    expect(text).not.toMatch(/outlines?/i);
  });

  it('renders the claim chip through ClaimChip, and the rules stop an unknown or misplaced claim', () => {
    renderHome();
    const chip = document.querySelector('[data-claim="jump-to-blocked"]')!;
    expect(chip).toHaveTextContent('Preview');
    expect(chip.tagName).toBe('SPAN'); // text, not a link
    expect(() => renderToStaticMarkup(<ClaimChip id="no-such-claim" surface="home" />)).toThrow(/unknown claim/);
  });
});

describe('needs-you board', () => {
  it('renders every row in its final state: a status only on agents, real text plus aria-hidden flaps, one needs-input row', () => {
    renderHome();
    const rows = [...document.querySelectorAll('#needs-you [data-row]')];
    expect(rows).toHaveLength(5);
    const needs = rows.filter((r) => r.getAttribute('data-state') === 'needs');
    expect(needs).toHaveLength(1);
    const refactor = rows.find((r) => r.getAttribute('data-row') === 'refactor') as HTMLElement;
    expect(needs[0]).toBe(refactor);
    expect(within(refactor).getByText('Needs input', { selector: '.sr-only' })).toBeInTheDocument();
    expect(refactor.textContent).toMatch(/status observed/);
    expect(flapWords(refactor)).toBe('Needs input');
    expect(refactor.querySelector('[data-fl]')!.closest('[aria-hidden="true"]')).not.toBeNull();
    const docs = rows.find((r) => r.getAttribute('data-row') === 'docs') as HTMLElement;
    expect(flapWords(docs)).toBe('Succeeded');
    expect(docs.textContent).toMatch(/status claimed/);
    for (const id of ['build', 'tests', 'logs']) {
      const r = rows.find((x) => x.getAttribute('data-row') === id) as HTMLElement;
      expect(r.querySelector('[data-fl]')).toBeNull();
      expect(r).toHaveTextContent('Running');
      expect(r.getAttribute('data-state')).toBe('running');
    }
    expect(document.getElementById('needs-you')!.textContent).toMatch(/Sample, not live/);
    expect(screen.getAllByText('⌘J', { selector: 'kbd' })).toHaveLength(2);
  });
});

describe('needs-you board playback', () => {
  /** An IntersectionObserver whose callbacks only reach observers that are still connected. */
  const observers: { cb: (e: { isIntersecting: boolean }[]) => void; live: boolean }[] = [];
  const see = () => observers.filter((o) => o.live).forEach((o) => o.cb([{ isIntersecting: true }]));
  // A callback that was already queued when its observer was disconnected still arrives: the guard must absorb it.
  const seeStale = () => observers.forEach((o) => o.cb([{ isIntersecting: true }]));
  const mq = (small: boolean) =>
    vi.stubGlobal('matchMedia', (q: string) => ({
      matches: small && q.includes('max-width'),
      media: q,
      addEventListener() {},
      removeEventListener() {},
    }));
  beforeEach(() => {
    vi.useFakeTimers();
    observers.length = 0;
    class IO {
      o: (typeof observers)[number];
      constructor(cb: (e: { isIntersecting: boolean }[]) => void) {
        this.o = { cb, live: false };
      }
      // Only the board's observer counts here; the other sections' scenes have their own tests.
      observe(el: Element) {
        if (!el.closest('#needs-you')) return;
        observers.push(this.o);
        this.o.live = true;
      }
      disconnect() {
        this.o.live = false;
      }
      unobserve() {}
    }
    vi.stubGlobal('IntersectionObserver', IO);
    mq(false);
  });
  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
    document.documentElement.dataset.motion = 'on';
  });

  const row = (id: string) => document.querySelector(`[data-row="${id}"]`) as HTMLElement;
  const button = () => screen.getByRole('button', { name: /(Play|Replay) sample/ });

  it('waits off-screen in the starting state, plays once when seen, announces, and replays on request', async () => {
    renderHome();
    expect(flapWords(row('refactor'))).toBe('Working');
    expect(row('refactor').dataset.state).toBe('working');
    expect(button()).toHaveTextContent('Play sample');

    await act(async () => {
      see();
      await vi.advanceTimersByTimeAsync(10_000);
    });
    expect(flapWords(row('refactor'))).toBe('Needs input');
    expect(flapWords(row('docs'))).toBe('Succeeded');
    expect(row('refactor').dataset.state).toBe('needs');
    expect(screen.getByRole('status')).toHaveTextContent('refactor: Needs input, observed');
    expect(screen.getByRole('status')).toHaveTextContent('docs: Succeeded, claimed');
    expect(button()).toHaveTextContent('Replay sample');
    expect(button()).toHaveAttribute('aria-disabled', 'false');

    // Seeing it again does not replay (its observer is disconnected); the button does.
    await act(async () => {
      seeStale();
    });
    expect(flapWords(row('refactor'))).toBe('Needs input');
    await act(async () => {
      fireEvent.click(button());
    });
    expect(flapWords(row('refactor'))).toBe('Working');
    expect(button()).toHaveAttribute('aria-disabled', 'true');
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10_000);
    });
    expect(flapWords(row('refactor'))).toBe('Needs input');
    expect(button()).toHaveAttribute('aria-disabled', 'false');
  });

  it('keeps focus on the button while a play runs and ignores a second activation', async () => {
    renderHome();
    await act(async () => {
      see();
      await vi.advanceTimersByTimeAsync(10_000);
    });
    button().focus();
    await act(async () => {
      fireEvent.click(button());
    });
    expect(button()).toHaveAttribute('aria-disabled', 'true');
    expect(document.activeElement).toBe(button());
    await act(async () => {
      fireEvent.click(button()); // ignored while playing
      await vi.advanceTimersByTimeAsync(10_000);
    });
    expect(document.activeElement).toBe(button());
    expect(flapWords(row('refactor'))).toBe('Needs input');
  });

  it('on a narrow screen nothing autoplays: the final state shows and Play starts it', async () => {
    mq(true);
    renderHome();
    expect(observers).toHaveLength(0);
    expect(flapWords(row('refactor'))).toBe('Needs input');
    expect(button()).toHaveTextContent('Play sample');
    await act(async () => {
      fireEvent.click(button());
    });
    expect(flapWords(row('refactor'))).toBe('Working');
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10_000);
    });
    expect(flapWords(row('refactor'))).toBe('Needs input');
    expect(button()).toHaveTextContent('Replay sample');
  });

  it('with motion off the final state is there at once and never changes', async () => {
    document.documentElement.dataset.motion = 'off';
    renderHome();
    expect(flapWords(row('refactor'))).toBe('Needs input');
    expect(row('refactor').dataset.state).toBe('needs');
    await act(async () => {
      see();
      await vi.advanceTimersByTimeAsync(10_000);
    });
    expect(flapWords(row('refactor'))).toBe('Needs input');
    expect(flapWords(row('docs'))).toBe('Succeeded');
    expect(screen.getByRole('status')).toHaveTextContent('');
  });
});
