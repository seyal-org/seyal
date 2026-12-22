// The analytics runtime. It is a lazy chunk: `AnalyticsTrigger` imports it after idle time or the first
// interaction, so none of it is in the JavaScript every page loads. It wires events to the page by
// delegation (`data-evt` markup, GitHub links, a `seyal:evt` document event, `[data-section]` markers), so
// the rest of the site never imports analytics code.
import { createAdapter } from './adapters.ts';
import type { ActiveAnalytics } from './config.ts';
import { isOptedOut } from './signals.ts';
import { createTracker, type Landing, type Track } from './track.ts';
import { startVitals } from './vitals.ts';

export type Controller = { readonly navigate: () => void; readonly stop: () => void };

/** Events counted on pointer-over instead of click, once per page view and only as totals. */
const HOVER_EVENTS = new Set(['language_hover']);

/** `data-evt-state="beta"` becomes the prop `state`. */
function propsOf(el: HTMLElement): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [k, v] of Object.entries(el.dataset)) {
    if (k.length > 3 && k.startsWith('evt') && v !== undefined) out[k.charAt(3).toLowerCase() + k.slice(4)] = v;
  }
  return out;
}

const githubKind = (u: URL) => {
  const seg = u.pathname.split('/')[3] ?? '';
  return seg === 'releases' || seg === 'issues' || seg === 'security' ? seg : 'repo';
};

export function createAnalytics(cfg: ActiveAnalytics, landing: Landing, win: Window = window): Controller {
  const doc = win.document;
  const nav = win.navigator as Navigator & { msDoNotTrack?: unknown };
  const track: Track = createTracker({
    adapter: createAdapter(cfg),
    optedOut: () => isOptedOut(nav, win as unknown as { doNotTrack?: unknown }, () => win.localStorage),
    // A provider build counts only on its own host: previews, localhost and other copies stay silent.
    allowed: () => cfg.provider === 'console' || (cfg.provider === 'plausible' && win.location.hostname === cfg.host),
    href: () => win.location.href,
  });

  let lastPath: string | null = null;
  const seen = new Set<string>();
  let sections: IntersectionObserver | undefined;

  const observeSections = () => {
    sections?.disconnect();
    if (!('IntersectionObserver' in win)) return;
    sections = new IntersectionObserver(
      (entries) => {
        for (const e of entries) {
          const id = (e.target as HTMLElement).dataset.section ?? '';
          if (!e.isIntersecting || seen.has(`s:${id}`)) continue;
          seen.add(`s:${id}`);
          sections?.unobserve(e.target);
          track('section_reached', { section: id });
        }
      },
      { threshold: 0.5 },
    );
    doc.querySelectorAll<HTMLElement>('[data-section]').forEach((el) => sections?.observe(el));
  };

  const navigate = () => {
    if (lastPath === win.location.pathname) return;
    lastPath = win.location.pathname;
    seen.clear();
    track('pageview', {});
    observeSections();
  };

  const onClick = (e: MouseEvent) => {
    const t = e.target instanceof Element ? e.target : null;
    const marked = t?.closest<HTMLElement>('[data-evt]');
    if (marked && !HOVER_EVENTS.has(marked.dataset.evt ?? '')) {
      track(marked.dataset.evt ?? '', propsOf(marked));
      return;
    }
    const a = t?.closest<HTMLAnchorElement>('a[href]');
    if (!a) return;
    try {
      const u = new URL(a.href);
      if (u.hostname === 'github.com') track('outbound_github_click', { kind: githubKind(u) });
    } catch {
      // not a URL: not an outbound link
    }
  };
  const onOver = (e: Event) => {
    const marked = e.target instanceof Element ? e.target.closest<HTMLElement>('[data-evt]') : null;
    const name = marked?.dataset.evt ?? '';
    if (!marked || !HOVER_EVENTS.has(name) || seen.has(`h:${name}`)) return;
    seen.add(`h:${name}`);
    track(name, propsOf(marked));
  };
  // In-app code (the search dialog) announces an event without importing this module.
  const onCustom = (e: Event) => {
    const d = (e as CustomEvent<{ name?: unknown; props?: unknown }>).detail;
    track(typeof d?.name === 'string' ? d.name : '', d?.props);
  };

  doc.addEventListener('click', onClick);
  doc.addEventListener('pointerover', onOver, { passive: true });
  doc.addEventListener('focusin', onOver, { passive: true });
  doc.addEventListener('seyal:evt', onCustom);

  if (Math.random() < cfg.vitalsSample) {
    startVitals((list) => {
      for (const v of list) track('web_vitals', v);
    });
  }
  // The landing page is counted with the address and referrer captured at load, even when the visitor has
  // already moved on; then the current page, if it is a different one.
  const landed = (() => {
    try {
      return new URL(landing.href).pathname;
    } catch {
      return null;
    }
  })();
  if (landed !== null) {
    lastPath = landed;
    track('pageview', {}, { landing });
    observeSections();
  }
  navigate();
  return {
    navigate,
    stop: () => {
      sections?.disconnect();
      doc.removeEventListener('click', onClick);
      doc.removeEventListener('pointerover', onOver);
      doc.removeEventListener('focusin', onOver);
      doc.removeEventListener('seyal:evt', onCustom);
    },
  };
}

let instance: Controller | undefined;

/** Starts counting for this page load. Calling it again does nothing. */
export function start(cfg: ActiveAnalytics, landing: Landing): void {
  instance ??= createAnalytics(cfg, landing);
}

/** The route changed inside the site. */
export function navigate(): void {
  instance?.navigate();
}
