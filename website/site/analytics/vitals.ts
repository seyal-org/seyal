// A small first-party web-vitals measurement with PerformanceObserver (no library). One report per page load,
// sent when the page is hidden. Definitions follow https://web.dev/articles/vitals; thresholds are the
// published "good" and "poor" limits. Values are rounded so a report cannot single out a visit.

type Rating = 'good' | 'needs-improvement' | 'poor';
export type Vital = { readonly metric: 'LCP' | 'CLS' | 'INP'; readonly rating: Rating; readonly value: number };

const LIMITS = { LCP: [2500, 4000], INP: [200, 500], CLS: [100, 250] } as const; // CLS in thousandths

export function rate(metric: Vital['metric'], value: number): Rating {
  const [good, poor] = LIMITS[metric];
  return value <= good ? 'good' : value <= poor ? 'needs-improvement' : 'poor';
}

const STEP = { LCP: 100, INP: 8, CLS: 5 } as const;

/** Round to a coarse step; CLS is reported in thousandths. */
export function roundValue(metric: Vital['metric'], raw: number): number {
  const v = metric === 'CLS' ? raw * 1000 : raw;
  return Math.max(0, Math.round(v / STEP[metric]) * STEP[metric]);
}

/** Cumulative layout shift: the largest session window (gap under 1 s, window under 5 s), ignoring input-caused shifts. */
export function nextCls(
  state: { value: number; windowValue: number; windowStart: number; last: number },
  entry: { value: number; startTime: number; hadRecentInput: boolean },
) {
  if (entry.hadRecentInput) return state;
  const sameWindow = entry.startTime - state.last < 1000 && entry.startTime - state.windowStart < 5000;
  const windowValue = sameWindow ? state.windowValue + entry.value : entry.value;
  const windowStart = sameWindow ? state.windowStart : entry.startTime;
  return { value: Math.max(state.value, windowValue), windowValue, windowStart, last: entry.startTime };
}

type Observe = (type: string, cb: (entries: PerformanceEntryList) => void, opts?: PerformanceObserverInit) => void;

const observeWith: Observe = (type, cb, opts) => {
  try {
    new PerformanceObserver((list) => cb(list.getEntries())).observe({ type, buffered: true, ...opts } as PerformanceObserverInit);
  } catch {
    // The entry type is not supported by this browser: that metric is simply not reported.
  }
};

/**
 * Starts the observers; `report` gets the vitals once, when the page is first hidden. INP is the longest
 * interaction (the 98th percentile for pages with 50+ interactions is not approximated).
 */
export function startVitals(report: (v: Vital[]) => void, observe: Observe = observeWith, onHidden = defaultOnHidden) {
  let lcp = -1;
  let inp = -1;
  let cls = { value: 0, windowValue: 0, windowStart: 0, last: -Infinity };
  let sawShift = false;
  const interactions = new Map<number, number>();
  observe('largest-contentful-paint', (es) => {
    const last = es[es.length - 1];
    if (last) lcp = last.startTime;
  });
  observe('layout-shift', (es) => {
    for (const e of es as unknown as { value: number; startTime: number; hadRecentInput: boolean }[]) {
      sawShift = true;
      cls = nextCls(cls, e);
    }
  });
  observe(
    'event',
    (es) => {
      for (const e of es as unknown as { interactionId?: number; duration: number }[]) {
        if (!e.interactionId) continue;
        interactions.set(e.interactionId, Math.max(interactions.get(e.interactionId) ?? 0, e.duration));
        inp = Math.max(inp, interactions.get(e.interactionId) ?? 0);
      }
    },
    { durationThreshold: 40 } as PerformanceObserverInit,
  );
  let done = false;
  onHidden(() => {
    if (done) return;
    done = true;
    const out: Vital[] = [];
    const push = (metric: Vital['metric'], raw: number) => {
      const value = roundValue(metric, raw);
      out.push({ metric, rating: rate(metric, metric === 'CLS' ? raw * 1000 : raw), value });
    };
    if (lcp >= 0) push('LCP', lcp);
    if (inp >= 0) push('INP', inp);
    // CLS 0 is a real, good measurement once the page has been laid out.
    if (sawShift || lcp >= 0) push('CLS', cls.value);
    if (out.length > 0) report(out);
  });
}

function defaultOnHidden(cb: () => void) {
  const h = () => {
    if (document.visibilityState === 'hidden') cb();
  };
  document.addEventListener('visibilitychange', h);
  addEventListener('pagehide', cb);
}
