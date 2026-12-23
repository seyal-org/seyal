// The event registry: the only list of what this website can count. `track()` rejects any name that is not
// here, validates props against the spec (unknown props are dropped, a bad value drops the whole event), and
// the privacy page is generated from this same list, so the page cannot drift from the code.
//
// Props are plain data, not zod objects: the runtime chunk loads on every visit and zod/mini alone weighs
// about 15 KB gzip there. `events-zod.ts` derives the zod schemas from this data for tests and tooling, and a
// test checks that the two validators agree.

/** Ids that come from our own markup (section ids, demo ids, script codes). */
export const ID_PATTERN = /^[a-z0-9][a-z0-9-]{0,31}$/i;

export type PropSpec =
  | { readonly type: 'enum'; readonly values: readonly string[] }
  | { readonly type: 'id' }
  | { readonly type: 'int'; readonly min: number; readonly max: number };

const en = <const V extends readonly string[]>(...values: V) => ({ type: 'enum', values }) as const;
const ID = { type: 'id' } as const;
const state = en('none', 'beta', 'stable');

export type EventSpec = {
  readonly name: string;
  /** `wired`: markup or code fires it today. `planned`: the hook lands with the page that needs it; the privacy page does not list it yet. */
  readonly status: 'wired' | 'planned';
  /** false: sent with `interactive: false` so the provider does not count it against bounce rate. */
  readonly interactive?: false;
  readonly props: Readonly<Record<string, PropSpec>>;
  /** One plain sentence for the privacy page: what is counted. */
  readonly collects: string;
  /** Where in the site it fires. */
  readonly firedBy: string;
  /** Each prop with the values it can take, for the privacy page. */
  readonly propDocs: Readonly<Record<string, string>>;
};

export const EVENTS = {
  pageview: {
    name: 'pageview',
    status: 'wired',
    props: {},
    collects: 'A page was opened.',
    firedBy: 'Page load and every in-site navigation',
    propDocs: {},
  },
  download_click: {
    name: 'download_click',
    status: 'planned',
    props: { state, target: en('releases', 'source', 'zip', 'brew') },
    collects: 'A download or release link was used.',
    firedBy: 'Download links, on pages that show them',
    propDocs: {
      state: 'release state shown at the time',
      target: 'which kind of link',
    },
  },
  copy_install_command: {
    name: 'copy_install_command',
    status: 'planned',
    props: { channel: en('source', 'beta', 'stable') },
    collects: 'An install command was copied. It exists only when a release allows install commands.',
    firedBy: 'Copy button next to an install command',
    propDocs: { channel: 'which channel' },
  },
  docs_search_open: {
    name: 'docs_search_open',
    status: 'wired',
    props: {},
    collects: 'The search dialog was opened. What you type is never sent.',
    firedBy: 'Opening the search dialog',
    propDocs: {},
  },
  section_reached: {
    name: 'section_reached',
    status: 'planned',
    interactive: false,
    props: { section: ID },
    collects: 'A section of the home page scrolled into view, once per visit to the page.',
    firedBy: 'Home page sections',
    propDocs: { section: 'the section id written in the page markup' },
  },
  demo_replay: {
    name: 'demo_replay',
    status: 'planned',
    props: { demo: ID },
    collects: 'A demo was replayed.',
    firedBy: 'Replay button of a demo',
    propDocs: { demo: 'the demo id written in the page markup' },
  },
  language_hover: {
    name: 'language_hover',
    status: 'planned',
    props: { script: ID },
    collects: 'A writing system in the hero list was pointed at. Counted at most once per page view; only totals are useful.',
    firedBy: 'The list of scripts under the hero',
    propDocs: { script: 'the language code of the entry' },
  },
  outbound_github_click: {
    name: 'outbound_github_click',
    status: 'wired',
    props: { kind: en('repo', 'releases', 'issues', 'security') },
    collects: 'A link to the project on GitHub was used.',
    firedBy: 'Links to github.com',
    propDocs: { kind: 'which kind of link' },
  },
  web_vitals: {
    name: 'web_vitals',
    status: 'wired',
    interactive: false,
    props: {
      metric: en('LCP', 'CLS', 'INP'),
      rating: en('good', 'needs-improvement', 'poor'),
      // Milliseconds for LCP and INP, CLS times 1000, all rounded to a coarse step.
      value: { type: 'int', min: 0, max: 100000 },
    },
    collects: 'How quickly the page loaded and responded: three timing numbers, sent for about a quarter of visits when the page is closed.',
    firedBy: 'Browser performance observers, once per page load',
    propDocs: {
      metric: 'which measurement',
      rating: 'by the published thresholds',
      value: 'the measurement, rounded: milliseconds, or thousandths for CLS (a whole number)',
    },
  },
} as const satisfies Record<string, EventSpec>;

export type EventName = keyof typeof EVENTS;
type PropType<P> = P extends { readonly values: readonly (infer V)[] } ? V : P extends { readonly type: 'int' } ? number : string;
export type EventProps<N extends EventName> = { -readonly [K in keyof (typeof EVENTS)[N]['props']]: PropType<(typeof EVENTS)[N]['props'][K]> };

export const EVENT_NAMES = Object.keys(EVENTS) as EventName[];

/** The events something fires today; the privacy page lists these. */
export const WIRED_EVENT_NAMES = EVENT_NAMES.filter((n) => (EVENTS[n] as EventSpec).status === 'wired');

export const isEventName = (n: unknown): n is EventName => typeof n === 'string' && Object.hasOwn(EVENTS, n);

/** Longest string a prop may carry, and the characters no value may contain. */
export const MAX_PROP_LENGTH = 64;

export function matches(spec: PropSpec, v: unknown): v is string | number {
  if (spec.type === 'int') return typeof v === 'number' && Number.isInteger(v) && v >= spec.min && v <= spec.max;
  if (typeof v !== 'string' || v.length > MAX_PROP_LENGTH || /[?#]/.test(v)) return false;
  return spec.type === 'enum' ? spec.values.includes(v) : ID_PATTERN.test(v);
}

export type ParsedEvent = { readonly name: EventName; readonly props: Record<string, string | number>; readonly interactive: boolean };

/**
 * Allow-list: only the props the spec names are kept, in spec order; a missing or invalid one drops the event
 * (null). Strings are also capped at 64 characters and may not contain `?` or `#`, whatever the spec says.
 */
export function parseEvent(name: unknown, props: unknown): ParsedEvent | null {
  if (!isEventName(name)) return null;
  const given = typeof props === 'object' && props !== null ? (props as Record<string, unknown>) : {};
  const clean: Record<string, string | number> = {};
  for (const [key, spec] of Object.entries<PropSpec>(EVENTS[name].props)) {
    const v = Object.hasOwn(given, key) ? given[key] : undefined;
    if (!matches(spec, v)) return null;
    clean[key] = v;
  }
  return { name, props: clean, interactive: (EVENTS[name] as EventSpec).interactive !== false };
}
