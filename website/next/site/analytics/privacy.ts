// The privacy page's facts, built from the event registry and the build configuration so the page can only
// say what the code does. Pure data; `src/app/privacy/page.tsx` renders it.
import type { AnalyticsConfig } from './config.ts';
import { EVENTS, EVENT_NAMES, type EventSpec, type PropSpec } from './events.ts';

export const PRIVACY_LAST_UPDATED = '2026-12-22';

/** Provider facts, quoted from https://plausible.io/data-policy (read 2026-12-22). */
export const PROVIDER = {
  name: 'Plausible Analytics (cloud)',
  policyUrl: 'https://plausible.io/data-policy',
  region: 'European Union',
  retention: [
    'Aggregated site statistics have no retention limit while the subscription is active.',
    'Copies in the provider\u2019s encrypted backups are removed within 30 days.',
    'The provider states no retention period for raw event records.',
  ],
  handling: [
    'The provider says it does not store raw IP addresses or User-Agent strings.',
    'It uses them to derive browser, device and approximate location, and to compute a visitor identifier from a salt that is rotated and deleted every 24 hours, so a visitor cannot be followed from one day to the next.',
    'The provider says it uses no cookies, browser cache or local storage to identify visitors.',
  ],
} as const;

export type PrivacyState = 'off' | 'test' | 'on';

export type PrivacyEvent = { readonly name: string; readonly collects: string; readonly firedBy: string; readonly props: readonly string[] };

export type PrivacyModel = {
  readonly state: PrivacyState;
  readonly headline: string;
  readonly provider: typeof PROVIDER | null;
  /** Host that receives events, when counting is on. */
  readonly endpointHost: string | null;
  readonly events: readonly PrivacyEvent[];
};

const describe = (name: string, spec: PropSpec, doc: string): string =>
  spec.type === 'enum' ? `${name}: ${spec.values.join(', ')}` : `${name}: ${doc}`;

export function privacyModel(cfg: AnalyticsConfig): PrivacyModel {
  const state: PrivacyState = cfg.provider === 'plausible' ? 'on' : cfg.provider === 'console' ? 'test' : 'off';
  const events = EVENT_NAMES.map((n) => {
    const e: EventSpec = EVENTS[n];
    const props = Object.entries<PropSpec>(e.props).map(([k, s]) => describe(k, s, e.propDocs[k] ?? ''));
    return { name: e.name, collects: e.collects, firedBy: e.firedBy, props };
  });
  return {
    state,
    headline:
      state === 'on'
        ? 'This website counts visits without cookies.'
        : state === 'test'
          ? 'This is a test build: events are printed in the browser console and sent nowhere.'
          : 'This website does not count visits.',
    provider: state === 'on' ? PROVIDER : null,
    endpointHost: cfg.provider === 'plausible' ? new URL(cfg.endpoint).host : null,
    events,
  };
}
