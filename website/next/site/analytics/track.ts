// The one function every event goes through. Created once by boot.ts with the adapter and the page's signals.
import type { Adapter } from './adapters.ts';
import { parseEvent } from './events.ts';
import { sanitizeReferrer, sanitizeUrl } from './sanitize.ts';

export type TrackerDeps = {
  readonly adapter: Adapter;
  /** Visitor opted out (GPC or DNT). Called before every send. */
  readonly optedOut: () => boolean;
  /** Counting is allowed on this page (host matches the build, not an automated browser). */
  readonly allowed: () => boolean;
  readonly href: () => string;
  readonly referrer: () => string;
};

export type Track = (name: string, props?: unknown, opts?: { readonly referrer?: boolean }) => boolean;

/**
 * `track(name, props)` returns true when an event was handed to the adapter. It returns false, and nothing
 * leaves the page, for an unknown name, props that fail the schema, an opt-out signal, a disallowed host or a
 * URL that is not http(s). Unknown props are dropped. Only the first call of a page load sends the document
 * referrer (`opts.referrer`); later in-site navigations send none.
 */
export function createTracker(deps: TrackerDeps): Track {
  return (name, props, opts) => {
    if (deps.optedOut() || !deps.allowed()) return false;
    const parsed = parseEvent(name, props);
    if (parsed === null) return false;
    const url = sanitizeUrl(deps.href());
    if (url === null) return false;
    const own = new URL(url).origin;
    const referrer = opts?.referrer === true ? sanitizeReferrer(deps.referrer(), own) : '';
    deps.adapter.send({ name: parsed.name, url, referrer, props: parsed.props });
    return true;
  };
}
