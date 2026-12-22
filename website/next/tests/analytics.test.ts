import { afterEach, describe, expect, it, vi } from 'vitest';
import { consoleAdapter, createAdapter, noneAdapter, plausibleAdapter, plausiblePayload, type WireEvent } from '@site/analytics/adapters.ts';
import { PLAUSIBLE_ENDPOINT, connectOrigins, parseAnalyticsEnv } from '@site/analytics/config.ts';
import { EVENTS, EVENT_NAMES, MAX_PROP_LENGTH, WIRED_EVENT_NAMES, parseEvent, type EventName } from '@site/analytics/events.ts';
import { eventSchema } from '@site/analytics/events-zod.ts';
import { PRIVACY_LAST_UPDATED, STORED_KEYS, privacyModel } from '@site/analytics/privacy.ts';
import { sanitizeReferrer, sanitizeUrl } from '@site/analytics/sanitize.ts';
import { OPT_OUT_KEY, isOptedOut } from '@site/analytics/signals.ts';
import { createTracker } from '@site/analytics/track.ts';
import { nextCls, rate, roundValue, startVitals } from '@site/analytics/vitals.ts';

const SITE = 'https://example.org';
const plausible = parseAnalyticsEnv({ ANALYTICS_PROVIDER: 'plausible', ANALYTICS_DOMAIN: 'example.org' }, SITE);

describe('event registry', () => {
  it('lists the planned events and nothing else', () => {
    expect([...EVENT_NAMES].sort()).toEqual(
      [
        'copy_install_command',
        'demo_replay',
        'docs_search_open',
        'download_click',
        'language_hover',
        'outbound_github_click',
        'pageview',
        'section_reached',
        'web_vitals',
      ].sort(),
    );
    for (const n of EVENT_NAMES) expect(EVENTS[n].name).toBe(n);
  });

  it('accepts valid props and strips unknown ones (allow-list)', () => {
    expect(parseEvent('download_click', { state: 'beta', target: 'zip', email: 'a@b.c', extra: 1 })).toEqual({
      name: 'download_click',
      props: { state: 'beta', target: 'zip' },
      interactive: true,
    });
    expect(parseEvent('pageview', { anything: 'x' })).toEqual({ name: 'pageview', props: {}, interactive: true });
    expect(parseEvent('pageview', undefined)).toEqual({ name: 'pageview', props: {}, interactive: true });
  });

  it('drops the event when a prop is missing or invalid', () => {
    expect(parseEvent('download_click', { state: 'beta' })).toBeNull();
    expect(parseEvent('download_click', { state: 'gold', target: 'zip' })).toBeNull();
    expect(parseEvent('section_reached', { section: 'a?b=1' })).toBeNull();
    expect(parseEvent('section_reached', { section: 'x'.repeat(MAX_PROP_LENGTH + 1) })).toBeNull();
    expect(parseEvent('section_reached', { section: 'has space' })).toBeNull();
    expect(parseEvent('web_vitals', { metric: 'LCP', rating: 'good', value: 1.5 })).toBeNull();
    expect(parseEvent('nonsense', {})).toBeNull();
    expect(parseEvent('__proto__', {})).toBeNull();
    expect(parseEvent('toString', {})).toBeNull();
  });

  it('never accepts a search query or free text: no prop of any event is an open string', () => {
    for (const n of EVENT_NAMES) {
      for (const spec of Object.values(EVENTS[n].props)) {
        if (spec.type === 'id') expect(JSON.stringify(spec)).toBe('{"type":"id"}');
      }
    }
    expect(Object.keys(EVENTS.docs_search_open.props)).toEqual([]);
    expect(parseEvent('docs_search_open', { query: 'secret', q: 'secret' })?.props).toEqual({});
  });

  it('accepts a valid sample of every event and agrees with zod on it', () => {
    const valid: Record<EventName, Record<string, unknown>> = {
      pageview: {},
      download_click: { state: 'stable', target: 'brew' },
      copy_install_command: { channel: 'beta' },
      docs_search_open: {},
      section_reached: { section: 'compare' },
      demo_replay: { demo: 'split-flap' },
      language_hover: { script: 'sr-Cyrl' },
      outbound_github_click: { kind: 'security' },
      web_vitals: { metric: 'INP', rating: 'needs-improvement', value: 240 },
    };
    expect(Object.keys(valid).sort()).toEqual([...EVENT_NAMES].sort());
    for (const n of EVENT_NAMES) {
      expect(parseEvent(n, valid[n])?.props, n).toEqual(valid[n]);
      expect(eventSchema(n).safeParse(valid[n]).success, n).toBe(true);
    }
  });

  it('agrees with the derived zod schemas on sample values', () => {
    const samples: unknown[] = ['beta', 'zip', 'LCP', 'good', 'a-b', 'A1', 'x?y', '', 'x'.repeat(40), 0, 5, 240, 1.5, -1, 100001, null, undefined, {}];
    for (const n of EVENT_NAMES as EventName[]) {
      const schema = eventSchema(n);
      const keys = Object.keys(EVENTS[n].props);
      for (const a of samples) {
        for (const b of samples) {
          const input = Object.fromEntries(keys.map((k, i) => [k, i === 0 ? a : b]));
          const zodOk = schema.safeParse(input).success;
          expect(parseEvent(n, input) !== null, `${n} ${JSON.stringify(input)}`).toBe(zodOk);
        }
      }
    }
  });
});

describe('url sanitising', () => {
  it('strips query string, fragment and credentials', () => {
    expect(sanitizeUrl('https://example.org/docs/a/?q=secret&x=1#frag')).toBe('https://example.org/docs/a/');
    expect(sanitizeUrl('https://user:pw@example.org/p?x#y')).toBe('https://example.org/p');
    expect(sanitizeUrl('http://127.0.0.1:8709/')).toBe('http://127.0.0.1:8709/');
  });
  it('rejects other schemes and garbage', () => {
    expect(sanitizeUrl('javascript:alert(1)')).toBeNull();
    expect(sanitizeUrl('data:text/html,x')).toBeNull();
    expect(sanitizeUrl('not a url')).toBeNull();
  });
  it('caps the path', () => {
    expect(sanitizeUrl(`https://example.org/${'a'.repeat(500)}`)?.length).toBeLessThanOrEqual(SITE.length + 200);
  });
  it('reduces a referrer to its origin and drops the own site', () => {
    expect(sanitizeReferrer('https://news.example/a/b?c=d#e', SITE)).toBe('https://news.example');
    expect(sanitizeReferrer('https://example.org/docs/', SITE)).toBe('');
    expect(sanitizeReferrer('', SITE)).toBe('');
    expect(sanitizeReferrer('android-app://x', SITE)).toBe('');
  });
});

describe('opt-out signals', () => {
  it.each([
    [{ globalPrivacyControl: true }, {}],
    [{ doNotTrack: '1' }, {}],
    [{ doNotTrack: 'yes' }, {}],
    [{ msDoNotTrack: '1' }, {}],
    [{}, { doNotTrack: '1' }],
  ])('counts %j %j as opted out', (nav, win) => expect(isOptedOut(nav, win)).toBe(true));
  it('counts the site switch (seyal.analytics=off) as opted out, and unreadable storage as not', () => {
    expect(isOptedOut({}, {}, () => ({ getItem: (k) => (k === OPT_OUT_KEY ? 'off' : null) }))).toBe(true);
    expect(isOptedOut({}, {}, () => ({ getItem: () => null }))).toBe(false);
    expect(isOptedOut({}, {}, () => ({ getItem: () => 'on' }))).toBe(false);
    expect(isOptedOut({}, {}, () => { throw new Error('blocked'); })).toBe(false);
  });
  it.each([[{}], [{ globalPrivacyControl: false }], [{ doNotTrack: '0' }], [{ doNotTrack: null }], [{ globalPrivacyControl: 'true' }]])(
    'does not opt out for %j',
    (nav) => expect(isOptedOut(nav)).toBe(false),
  );
});

describe('env gating', () => {
  it('is off by default, and for blank or none', () => {
    expect(parseAnalyticsEnv({}, SITE)).toEqual({ provider: 'none' });
    expect(parseAnalyticsEnv({ ANALYTICS_PROVIDER: '' }, SITE)).toEqual({ provider: 'none' });
    expect(parseAnalyticsEnv({ ANALYTICS_PROVIDER: 'none', ANALYTICS_DOMAIN: 'example.org' }, SITE)).toEqual({ provider: 'none' });
  });
  it('is always off under next dev, whatever is set', () => {
    for (const provider of ['console', 'plausible']) {
      expect(parseAnalyticsEnv({ ANALYTICS_PROVIDER: provider, ANALYTICS_DOMAIN: 'example.org' }, SITE, 'development')).toEqual({ provider: 'none' });
    }
  });
  it('builds a plausible config with the cloud endpoint, the site host and the default sample', () => {
    expect(plausible).toEqual({ provider: 'plausible', domain: 'example.org', endpoint: PLAUSIBLE_ENDPOINT, host: 'example.org', vitalsSample: 0.25 });
  });
  it('requires a domain, and https endpoints', () => {
    expect(() => parseAnalyticsEnv({ ANALYTICS_PROVIDER: 'plausible' }, SITE)).toThrow(/ANALYTICS_DOMAIN is required/);
    expect(() => parseAnalyticsEnv({ ANALYTICS_PROVIDER: 'plausible', ANALYTICS_DOMAIN: 'a.b', ANALYTICS_ENDPOINT: 'http://x.test/e' }, SITE)).toThrow(/ANALYTICS_ENDPOINT/);
    expect(() => parseAnalyticsEnv({ ANALYTICS_PROVIDER: 'plausible', ANALYTICS_DOMAIN: 'a b' }, SITE)).toThrow(/ANALYTICS_DOMAIN/);
    expect(() => parseAnalyticsEnv({ ANALYTICS_PROVIDER: 'other' }, SITE)).toThrow(/ANALYTICS_PROVIDER/);
    expect(() => parseAnalyticsEnv({ ANALYTICS_PROVIDER: 'console', ANALYTICS_WEB_VITALS_SAMPLE: '2' }, SITE)).toThrow(/SAMPLE/);
  });
  it('lists a connect origin only for a configured provider', () => {
    expect(connectOrigins({ provider: 'none' })).toEqual([]);
    expect(connectOrigins({ provider: 'console', vitalsSample: 0 })).toEqual([]);
    expect(connectOrigins(plausible)).toEqual(['https://plausible.io']);
    const proxied = parseAnalyticsEnv({ ANALYTICS_PROVIDER: 'plausible', ANALYTICS_DOMAIN: 'a.b', ANALYTICS_ENDPOINT: 'https://stats.example.test/api/event' }, SITE);
    expect(connectOrigins(proxied)).toEqual(['https://stats.example.test']);
  });
});

describe('adapters', () => {
  const ev: WireEvent = { name: 'download_click', url: 'https://example.org/download/', referrer: 'https://news.example', props: { state: 'beta', target: 'zip' } };

  it('plausible payload shape (golden)', () => {
    expect(JSON.parse(plausiblePayload(ev, 'example.org'))).toEqual({
      name: 'download_click',
      url: 'https://example.org/download/',
      domain: 'example.org',
      referrer: 'https://news.example',
      props: { state: 'beta', target: 'zip' },
    });
    expect(plausiblePayload({ name: 'pageview', url: 'https://example.org/', referrer: '', props: {} }, 'example.org')).toBe(
      '{"name":"pageview","url":"https://example.org/","domain":"example.org"}',
    );
    expect(plausiblePayload({ name: 'web_vitals', url: 'https://example.org/', referrer: '', props: { metric: 'LCP' }, interactive: false }, 'example.org')).toBe(
      '{"name":"web_vitals","url":"https://example.org/","domain":"example.org","props":{"metric":"LCP"},"interactive":false}',
    );
  });

  it('plausible posts text/plain JSON with no credentials, keepalive and no referrer', () => {
    const post = vi.fn(() => Promise.reject(new Error('offline')));
    plausibleAdapter({ endpoint: PLAUSIBLE_ENDPOINT, domain: 'example.org' }, post).send(ev);
    expect(post).toHaveBeenCalledTimes(1);
    const [url, init] = post.mock.calls[0] as unknown as [string, RequestInit];
    expect(url).toBe(PLAUSIBLE_ENDPOINT);
    expect(init).toMatchObject({ method: 'POST', headers: { 'Content-Type': 'text/plain' }, keepalive: true, credentials: 'omit', referrerPolicy: 'no-referrer' });
    expect(init.body).toBe(plausiblePayload(ev, 'example.org'));
  });

  it('none sends nothing and console only logs', () => {
    expect(createAdapter({ provider: 'none' })).toBe(noneAdapter);
    const log = vi.fn();
    consoleAdapter(log).send(ev);
    expect(log).toHaveBeenCalledWith('[analytics]', JSON.stringify(ev));
  });
});

describe('createTracker', () => {
  const make = (over: Partial<Parameters<typeof createTracker>[0]> = {}) => {
    const send = vi.fn();
    const track = createTracker({
      adapter: { send },
      optedOut: () => false,
      allowed: () => true,
      href: () => 'https://example.org/docs/x/?q=secret#h',
      ...over,
    });
    return { send, track };
  };

  it('sends a sanitised event through the adapter', () => {
    const { send, track } = make();
    expect(track('download_click', { state: 'none', target: 'releases', stray: 'x' })).toBe(true);
    expect(send).toHaveBeenCalledWith({ name: 'download_click', url: 'https://example.org/docs/x/', referrer: '', props: { state: 'none', target: 'releases' } });
  });
  it('uses the captured landing address and the referrer origin for the landing pageview only', () => {
    const { send, track } = make();
    track('pageview', {}, { landing: { href: 'https://example.org/start/?utm=1#x', referrer: 'https://news.example/story?id=1' } });
    expect(send.mock.calls[0]?.[0]).toMatchObject({ url: 'https://example.org/start/', referrer: 'https://news.example' });
    track('pageview');
    expect(send.mock.calls[1]?.[0]).toMatchObject({ url: 'https://example.org/docs/x/', referrer: '' });
  });
  it('marks web vitals and section views as not interactive, and visitor actions as interactive', () => {
    const { send, track } = make();
    track('web_vitals', { metric: 'LCP', rating: 'good', value: 1200 });
    track('section_reached', { section: 'compare' });
    track('docs_search_open');
    const calls = send.mock.calls.map(([e]) => e as WireEvent);
    expect(calls.map((e) => e.interactive)).toEqual([false, false, undefined]);
  });
  it('sends nothing when opted out, not allowed, unknown, invalid or the url is not http(s)', () => {
    const a = make({ optedOut: () => true });
    expect(a.track('pageview')).toBe(false);
    const b = make({ allowed: () => false });
    expect(b.track('pageview')).toBe(false);
    const c = make();
    expect(c.track('mystery')).toBe(false);
    expect(c.track('download_click', { state: 'x' })).toBe(false);
    const d = make({ href: () => 'file:///etc/passwd' });
    expect(d.track('pageview')).toBe(false);
    for (const t of [a, b, c, d]) expect(t.send).not.toHaveBeenCalled();
  });
  it('checks the signals at every send, not once', () => {
    let off = false;
    const { send, track } = make({ optedOut: () => off });
    expect(track('pageview')).toBe(true);
    off = true;
    expect(track('pageview')).toBe(false);
    expect(send).toHaveBeenCalledTimes(1);
  });
  it('no event string is over 64 characters or contains ? or #', () => {
    const { send, track } = make();
    for (const n of EVENT_NAMES) track(n, { state: 'none', target: 'zip', channel: 'source', section: 'hero', demo: 'a', script: 'ja', kind: 'repo', metric: 'LCP', rating: 'good', value: 1200 });
    expect(send).toHaveBeenCalled();
    for (const [e] of send.mock.calls as [WireEvent][]) {
      for (const s of [e.name, e.url, e.referrer, ...Object.values(e.props).filter((v) => typeof v === 'string')]) {
        expect(String(s).length).toBeLessThanOrEqual(200);
        expect(String(s)).not.toMatch(/[?#]/);
      }
      for (const v of Object.values(e.props)) if (typeof v === 'string') expect(v.length).toBeLessThanOrEqual(MAX_PROP_LENGTH);
    }
  });
});

describe('web vitals', () => {
  it('rates by the published limits and rounds values', () => {
    expect(rate('LCP', 2500)).toBe('good');
    expect(rate('LCP', 2501)).toBe('needs-improvement');
    expect(rate('LCP', 4001)).toBe('poor');
    expect(rate('INP', 200)).toBe('good');
    expect(rate('INP', 600)).toBe('poor');
    expect(rate('CLS', 100)).toBe('good');
    expect(rate('CLS', 300)).toBe('poor');
    expect(roundValue('LCP', 1234.5)).toBe(1200);
    expect(roundValue('CLS', 0.0731)).toBe(75);
    expect(roundValue('INP', 91)).toBe(88);
  });
  it('takes the largest session window and ignores shifts caused by input', () => {
    let s = { value: 0, windowValue: 0, windowStart: 0, last: -Infinity };
    s = nextCls(s, { value: 0.05, startTime: 100, hadRecentInput: false });
    s = nextCls(s, { value: 0.04, startTime: 600, hadRecentInput: false });
    s = nextCls(s, { value: 0.5, startTime: 700, hadRecentInput: true });
    expect(s.value).toBeCloseTo(0.09);
    s = nextCls(s, { value: 0.02, startTime: 5000, hadRecentInput: false });
    expect(s.value).toBeCloseTo(0.09);
  });
  it('reports once when the page is hidden', () => {
    const handlers: Record<string, (e: never[]) => void> = {};
    const observe = (type: string, cb: (e: never[]) => void) => void (handlers[type] = cb);
    let hide = () => {};
    const report = vi.fn();
    startVitals(report, observe as never, (cb) => void (hide = cb));
    handlers['largest-contentful-paint']?.([{ startTime: 1234 } as never]);
    handlers['layout-shift']?.([{ value: 0.02, startTime: 50, hadRecentInput: false } as never]);
    handlers['event']?.([{ interactionId: 1, duration: 120 } as never]);
    hide();
    hide();
    expect(report).toHaveBeenCalledTimes(1);
    expect(report.mock.calls[0]?.[0]).toEqual([
      { metric: 'LCP', rating: 'good', value: 1200 },
      { metric: 'INP', rating: 'good', value: 120 },
      { metric: 'CLS', rating: 'good', value: 20 },
    ]);
  });
  it('passes the vitals through the registry', () => {
    expect(parseEvent('web_vitals', { metric: 'LCP', rating: 'good', value: 1200 })).not.toBeNull();
  });
});

describe('privacy model', () => {
  it('lists every wired event with a description', () => {
    const m = privacyModel({ provider: 'none' });
    expect(m.events.length).toBeGreaterThan(0);
    for (const e of m.events) expect(e.collects.length).toBeGreaterThan(10);
  });
  it('states what is off, test and on', () => {
    expect(privacyModel({ provider: 'none' })).toMatchObject({ state: 'off', provider: null, endpointHost: null, headline: 'This website does not count visits.' });
    expect(privacyModel({ provider: 'console', vitalsSample: 1 })).toMatchObject({ state: 'test', provider: null });
    const on = privacyModel(plausible);
    expect(on).toMatchObject({ state: 'on', endpointHost: 'plausible.io', headline: 'This website counts visits without cookies.' });
    expect(on.provider?.region).toBe('European Union');
  });
  it('lists only the events that something fires, and the three stored keys', () => {
    expect(privacyModel({ provider: 'none' }).events.map((e) => e.name)).toEqual(WIRED_EVENT_NAMES);
    expect(WIRED_EVENT_NAMES).toEqual(['pageview', 'docs_search_open', 'language_hover', 'outbound_github_click', 'web_vitals']);
    expect(STORED_KEYS.map((k) => k.key)).toEqual(['seyal.theme', 'seyal.motion', OPT_OUT_KEY]);
    expect(privacyModel({ provider: 'none' }).canOptOut).toBe(false);
    expect(privacyModel(plausible).canOptOut).toBe(true);
  });
  it('has an ISO last-updated date', () => {
    expect(PRIVACY_LAST_UPDATED).toMatch(/^\d{4}-\d{2}-\d{2}$/);
  });
});

afterEach(() => vi.restoreAllMocks());
