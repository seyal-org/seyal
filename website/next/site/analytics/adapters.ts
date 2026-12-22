// Adapters: where a validated event goes. Selected by ANALYTICS_PROVIDER at build time. No vendor script is
// ever loaded; the plausible adapter posts JSON from our own code.
import type { AnalyticsConfig } from './config.ts';

/** An event after validation and sanitising, ready to leave the page. */
export type WireEvent = {
  readonly name: string;
  /** Origin and path only. */
  readonly url: string;
  /** Origin only, or ''. */
  readonly referrer: string;
  readonly props: Readonly<Record<string, string | number>>;
  /** false for events that are not a visitor action (web vitals, scrolling): they do not count against bounce rate. */
  readonly interactive?: false;
};

export type Adapter = { readonly send: (event: WireEvent) => void };

export const noneAdapter: Adapter = { send: () => {} };

/** Prints events to the browser console. Sends nothing anywhere; for development and tests. */
export function consoleAdapter(log: (...a: unknown[]) => void = console.debug): Adapter {
  return { send: (e) => log('[analytics]', JSON.stringify(e)) };
}

/**
 * Plausible Events API, documented at https://plausible.io/docs/events-api (read 2026-12-22):
 * `POST <endpoint>` (cloud: https://plausible.io/api/event), `Content-Type: application/json` or `text/plain`
 * (the body is parsed as JSON either way; text/plain avoids a CORS preflight), body
 * `{name, url, domain, referrer?, props?, interactive?}` (`interactive: false` keeps an event out of bounce rate). `name` is `pageview` or a custom event name, `props` holds at most
 * 30 scalar values (keys up to 300 and values up to 2,000 characters:
 * https://plausible.io/docs/custom-props/introduction). The visitor's User-Agent and IP are read by the server
 * from the request itself; we add no identifier. The API answers 202 even when it drops an event.
 */
export function plausiblePayload(e: WireEvent, domain: string): string {
  return JSON.stringify({
    name: e.name,
    url: e.url,
    domain,
    ...(e.referrer === '' ? {} : { referrer: e.referrer }),
    ...(Object.keys(e.props).length === 0 ? {} : { props: e.props }),
    ...(e.interactive === false ? { interactive: false } : {}),
  });
}

export type Post = (url: string, init: RequestInit) => unknown;

export function plausibleAdapter(
  cfg: { readonly endpoint: string; readonly domain: string },
  post: Post = (u, i) => fetch(u, i),
): Adapter {
  return {
    send(e) {
      // keepalive lets the request finish while the page closes (web vitals). No cookies: credentials omitted.
      const result = post(cfg.endpoint, {
        method: 'POST',
        headers: { 'Content-Type': 'text/plain' },
        body: plausiblePayload(e, cfg.domain),
        keepalive: true,
        credentials: 'omit',
        referrerPolicy: 'no-referrer',
      });
      // A failed analytics request is never an error for the visitor.
      if (result instanceof Promise) result.catch(() => {});
    },
  };
}

export function createAdapter(cfg: AnalyticsConfig): Adapter {
  if (cfg.provider === 'console') return consoleAdapter();
  if (cfg.provider === 'plausible') return plausibleAdapter(cfg);
  return noneAdapter;
}
