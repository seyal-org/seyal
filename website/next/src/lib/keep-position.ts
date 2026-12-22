// Keeps what the reader is looking at where it is when the layout moves under them. The pinned scenes reserve scroll
// length only while motion is on, so switching motion (or a scene giving up) would otherwise jump the page by
// thousands of pixels. The anchor is the sticky stage of a pinned scene in view, else the first top-level block that
// is still on screen. This module lives in the Home route chunk, not in the shared bundle: the scenes track the
// anchor's position while the page scrolls and, in a layout effect after a motion change (before paint), scroll by
// however far it moved.
const LINE = 100; // the reading line, px from the top of the viewport (below the title bar)

function anchor(): HTMLElement | null {
  const stage = [...document.querySelectorAll<HTMLElement>('[data-stage]')].find((w) => {
    const r = w.getBoundingClientRect();
    return r.top <= LINE && r.bottom > LINE;
  });
  if (stage?.firstElementChild) return stage.firstElementChild as HTMLElement;
  const blocks = [...document.querySelectorAll<HTMLElement>('main > *, footer')];
  return blocks.find((b) => b.getBoundingClientRect().bottom > LINE) ?? null;
}

let rec: { el: HTMLElement; top: number } | null = null;
let users = 0;

function record(): void {
  const el = anchor();
  rec = el ? { el, top: el.getBoundingClientRect().top } : null;
}

/** Starts recording the anchor's position on scroll and resize (shared by every scene). Returns the stop function. */
export function trackPosition(): () => void {
  if (users++ === 0) {
    record();
    window.addEventListener('scroll', record, { passive: true });
    window.addEventListener('resize', record);
    // Scroll events arrive a frame late. A click that switches motion right after a scroll would otherwise restore
    // to the anchor of the previous position, so take a fresh reading before the click's handlers run.
    document.addEventListener('click', record, true);
  }
  return () => {
    if (--users === 0) {
      window.removeEventListener('scroll', record);
      window.removeEventListener('resize', record);
      document.removeEventListener('click', record, true);
      rec = null;
    }
  };
}

/** After a layout change: scroll so the recorded anchor is back where it was on screen, then record again. */
export function restorePosition(): void {
  if (!rec || !rec.el.isConnected) return record();
  const delta = rec.el.getBoundingClientRect().top - rec.top;
  if (Math.abs(delta) > 0.5) window.scrollBy({ top: delta, behavior: 'instant' });
  record();
}

/** Runs a layout change and keeps the anchor in place. */
export function keepPosition(change: () => void): void {
  record();
  change();
  restorePosition();
}
