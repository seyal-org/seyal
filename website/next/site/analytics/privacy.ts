// The privacy page's facts, built from the event registry and the build configuration so the page can only
// say what the code does. Pure data; `src/app/privacy/page.tsx` renders it.
import type { AnalyticsConfig } from './config.ts';
import { EVENTS, WIRED_EVENT_NAMES, type EventSpec, type PropSpec } from './events.ts';
import { OPT_OUT_KEY } from './signals.ts';

/**
 * Set by hand when the page's facts change. It is not read from git because the static export is built from
 * shallow clones in CI, where the last commit date of a file is not reliable. A test checks the format.
 */
export const PRIVACY_LAST_UPDATED = '2026-12-22';

/** Everything this site keeps in your browser. Nothing here identifies a visitor. */
export const STORED_KEYS = [
  { key: 'seyal.theme', holds: 'dark or light, your theme choice' },
  { key: 'seyal.motion', holds: 'on or off, your motion choice' },
  { key: OPT_OUT_KEY, holds: 'off, only if you use the switch below; absent otherwise' },
] as const;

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
  /** The switch is offered whenever events could be sent or printed. */
  readonly canOptOut: boolean;
  /** What this build keeps in the browser; the opt-out key is only ever written by the switch, which exists only when counting does. */
  readonly storedKeys: readonly { readonly key: string; readonly holds: string }[];
};

const describe = (name: string, spec: PropSpec, doc: string): string =>
  spec.type === 'enum' ? `${name}: ${spec.values.join(', ')}` : `${name}: ${doc}`;

export function privacyModel(cfg: AnalyticsConfig): PrivacyModel {
  const state: PrivacyState = cfg.provider === 'plausible' ? 'on' : cfg.provider === 'console' ? 'test' : 'off';
  const events = WIRED_EVENT_NAMES.map((n) => {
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
    canOptOut: state !== 'off',
    storedKeys: STORED_KEYS.map((k) => (k.key === OPT_OUT_KEY && state === 'off' ? { key: k.key, holds: 'not used: this site is not counting, so it has no switch' } : { key: k.key, holds: k.holds })),
  };
}
