import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createAnalytics } from '@site/analytics/boot.ts';
import type { ActiveAnalytics } from '@site/analytics/config.ts';

const plausible = (host = 'localhost'): ActiveAnalytics => ({
  provider: 'plausible',
  domain: 'example.org',
  endpoint: 'https://stats.example.test/api/event',
  host,
  vitalsSample: 0,
});

let fetchMock: ReturnType<typeof vi.fn>;
const sent = () => fetchMock.mock.calls.map(([, init]) => JSON.parse((init as RequestInit).body as string) as Record<string, unknown>);
const stop: (() => void)[] = [];
const here = () => ({ href: location.href, referrer: document.referrer });
const run = (cfg: ActiveAnalytics, landing = here()) => {
  const c = createAnalytics(cfg, landing);
  stop.push(c.stop);
  return c;
};

beforeEach(() => {
  fetchMock = vi.fn(() => Promise.resolve(new Response('{}', { status: 202 })));
  vi.stubGlobal('fetch', fetchMock);
  history.replaceState(null, '', '/docs/a/?q=secret#frag');
  document.body.innerHTML = '';
  localStorage.clear();
  // jsdom cannot navigate: links in the tests only need to be clicked.
  document.addEventListener('click', (e) => e.preventDefault());
});
afterEach(() => {
  stop.splice(0).forEach((s) => s());
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  Object.defineProperty(navigator, 'globalPrivacyControl', { value: undefined, configurable: true });
  Object.defineProperty(navigator, 'doNotTrack', { value: null, configurable: true });
  localStorage.clear();
});

describe('analytics runtime', () => {
  it('sends one pageview with the address stripped of query and fragment, once per path', () => {
    const c = run(plausible());
    expect(sent()).toEqual([{ name: 'pageview', url: 'http://localhost:3000/docs/a/', domain: 'example.org' }]);
    c.navigate();
    expect(fetchMock).toHaveBeenCalledTimes(1);
    history.pushState(null, '', '/docs/b/?x=1');
    c.navigate();
    expect(sent().map((e) => e.url)).toEqual(['http://localhost:3000/docs/a/', 'http://localhost:3000/docs/b/']);
  });

  it('counts the landing page with the address and referrer captured at load, then the page the visitor is on now', () => {
    const landing = { href: 'http://localhost:3000/?utm=x#top', referrer: 'https://news.example/story?id=1' };
    history.replaceState(null, '', '/features/');
    run(plausible(), landing);
    expect(sent()).toEqual([
      { name: 'pageview', url: 'http://localhost:3000/', domain: 'example.org', referrer: 'https://news.example' },
      { name: 'pageview', url: 'http://localhost:3000/features/', domain: 'example.org' },
    ]);
  });

  it('does not repeat the landing page when the visitor has not moved', () => {
    run(plausible(), { href: location.href, referrer: '' });
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  it('sends section views as not interactive, once each', () => {
    let cb: IntersectionObserverCallback = () => {};
    vi.stubGlobal('IntersectionObserver', class { constructor(c: IntersectionObserverCallback) { cb = c; } observe() {} unobserve() {} disconnect() {} });
    document.body.innerHTML = '<section id="s" data-section="compare"></section>';
    run(plausible());
    fetchMock.mockClear();
    const entry = { isIntersecting: true, target: document.getElementById('s') } as unknown as IntersectionObserverEntry;
    cb([entry, entry], {} as IntersectionObserver);
    expect(sent()).toEqual([{ name: 'section_reached', url: 'http://localhost:3000/docs/a/', domain: 'example.org', props: { section: 'compare' }, interactive: false }]);
  });

  it('sends nothing once the visitor has used the switch on the privacy page', () => {
    const c = run(plausible());
    fetchMock.mockClear();
    localStorage.setItem('seyal.analytics', 'off');
    document.dispatchEvent(new CustomEvent('seyal:evt', { detail: { name: 'docs_search_open' } }));
    history.pushState(null, '', '/x/');
    c.navigate();
    expect(fetchMock).not.toHaveBeenCalled();
    localStorage.removeItem('seyal.analytics');
    document.dispatchEvent(new CustomEvent('seyal:evt', { detail: { name: 'docs_search_open' } }));
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  it('counts marked clicks with allow-listed props, and GitHub links by kind', () => {
    document.body.innerHTML = `
      <a id="dl" href="/download/" data-evt="download_click" data-evt-state="beta" data-evt-target="zip" data-evt-email="a@b.c">Get</a>
      <a id="gh" href="https://github.com/seyal-org/seyal/releases/tag/x?y=1">Releases</a>
      <a id="ext" href="https://example.com/">Other</a>
      <button id="bad" data-evt="download_click" data-evt-state="nope">x</button>
      <button id="unk" data-evt="made_up">x</button>`;
    run(plausible());
    fetchMock.mockClear();
    for (const id of ['dl', 'gh', 'ext', 'bad', 'unk']) (document.getElementById(id) as HTMLElement).dispatchEvent(new MouseEvent('click', { bubbles: true }));
    expect(sent().map((e) => [e.name, e.props])).toEqual([
      ['download_click', { state: 'beta', target: 'zip' }],
      ['outbound_github_click', { kind: 'releases' }],
    ]);
  });

  it('counts a language hover once per page view', () => {
    document.body.innerHTML = '<span id="l" data-evt="language_hover" data-evt-script="ja">日本語</span><span id="m" data-evt="language_hover" data-evt-script="ar">ع</span>';
    run(plausible());
    fetchMock.mockClear();
    document.getElementById('l')?.dispatchEvent(new MouseEvent('pointerover', { bubbles: true }));
    document.getElementById('m')?.dispatchEvent(new MouseEvent('pointerover', { bubbles: true }));
    expect(sent().map((e) => e.props)).toEqual([{ script: 'ja' }]);
  });

  it('takes events announced by in-app code', () => {
    run(plausible());
    fetchMock.mockClear();
    document.dispatchEvent(new CustomEvent('seyal:evt', { detail: { name: 'docs_search_open', props: { query: 'secret' } } }));
    document.dispatchEvent(new CustomEvent('seyal:evt', { detail: { name: 'evil' } }));
    expect(sent().map((e) => e.name)).toEqual(['docs_search_open']);
    expect(JSON.stringify(sent())).not.toContain('secret');
  });

  it.each([
    ['Global Privacy Control', 'globalPrivacyControl', true],
    ['Do Not Track', 'doNotTrack', '1'],
  ])('sends nothing when %s is on, even when it is switched on after start', (_n, key, value) => {
    const c = run(plausible());
    fetchMock.mockClear();
    Object.defineProperty(navigator, key, { value, configurable: true });
    document.dispatchEvent(new CustomEvent('seyal:evt', { detail: { name: 'docs_search_open' } }));
    history.pushState(null, '', '/other/');
    c.navigate();
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it('sends nothing on a host other than the build\'s host (preview, localhost, other copies)', () => {
    run(plausible('example.org'));
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it('creates no cookie and no local storage entry', () => {
    document.body.innerHTML = '<a id="dl" href="/d/" data-evt="download_click" data-evt-state="none" data-evt-target="source">x</a>';
    const setItem = vi.spyOn(Storage.prototype, 'setItem');
    run(plausible());
    document.getElementById('dl')?.dispatchEvent(new MouseEvent('click', { bubbles: true }));
    expect(fetchMock).toHaveBeenCalled();
    expect(document.cookie).toBe('');
    expect(localStorage.length).toBe(0);
    expect(sessionStorage.length).toBe(0);
    expect(setItem).not.toHaveBeenCalled();
    for (const [, init] of fetchMock.mock.calls) expect((init as RequestInit).credentials).toBe('omit');
  });

  it('the console build prints events and sends nothing over the network', () => {
    const log = vi.spyOn(console, 'debug').mockImplementation(() => {});
    run({ provider: 'console', vitalsSample: 0 });
    expect(log).toHaveBeenCalledWith('[analytics]', expect.stringContaining('"name":"pageview"'));
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it('stop removes the listeners', () => {
    document.body.innerHTML = '<a id="dl" href="/d/" data-evt="download_click" data-evt-state="none" data-evt-target="source">x</a>';
    const c = createAnalytics(plausible(), here());
    fetchMock.mockClear();
    c.stop();
    document.getElementById('dl')?.dispatchEvent(new MouseEvent('click', { bubbles: true }));
    expect(fetchMock).not.toHaveBeenCalled();
  });
});
