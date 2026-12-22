// Split-flap words. `planWord` is pure (tested); `setWord` and `playWord` touch the DOM. A word is a row of
// cells, each with a top half and a bottom half (`.h.t` and `.h.u`), both holding the same character in a <b>.
// A flip adds two short-lived moving halves (`ft` falls, `fb` lands) animated with the Web Animations API, so
// nothing runs after the last flap lands and no inline style attribute is ever part of the HTML.

export const FLAP_SET = " ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz.,'0123456789";

export type CellPlan = {
  readonly index: number;
  /** Characters to show in turn; the last is the target. */
  readonly chars: readonly string[];
  /** Start delay in ms, growing along the word so the flips ripple. */
  readonly delay: number;
};

export type FlapOptions = {
  readonly steps: number;
  readonly stagger: number;
  readonly half: number;
};
export const DEFAULT_FLAP: FlapOptions = { steps: 2, stagger: 55, half: 120 };

/** What each cell must do to turn `from` into `to`. Unchanged cells are left out. */
export function planWord(from: string, to: string, opts: FlapOptions = DEFAULT_FLAP): CellPlan[] {
  const n = Math.max(from.length, to.length);
  const a = from.padEnd(n, ' ');
  const b = to.padEnd(n, ' ');
  const plan: CellPlan[] = [];
  let order = 0;
  for (let i = 0; i < n; i++) {
    const x = a[i] as string;
    const y = b[i] as string;
    if (x === y) continue;
    const start = Math.max(0, FLAP_SET.indexOf(x));
    const end = FLAP_SET.indexOf(y);
    const size = FLAP_SET.length;
    const distance = ((((end < 0 ? 0 : end) - start) % size) + size) % size;
    const stride = Math.max(1, Math.floor(distance / (opts.steps + 1)));
    const chars: string[] = [];
    for (let k = 1; k <= opts.steps; k++) {
      const c = FLAP_SET[(start + k * stride) % size] as string;
      if (c !== x && c !== y && !chars.includes(c)) chars.push(c);
    }
    chars.push(y);
    plan.push({ index: i, chars, delay: order++ * opts.stagger });
  }
  return plan;
}

/** Wall-clock time a plan needs, in ms. */
export function planDuration(plan: readonly CellPlan[], opts: FlapOptions = DEFAULT_FLAP): number {
  return plan.reduce((m, c) => Math.max(m, c.delay + c.chars.length * opts.half * 2), 0);
}

const text = (c: string) => (c === ' ' ? '' : c);

function cellOf(parent: HTMLElement, cls: string): HTMLElement | null {
  return parent.querySelector<HTMLElement>(`:scope > .${cls}`);
}

/** Show `word` instantly (cells beyond its length are blank). */
export function setWord(cells: readonly HTMLElement[], word: string): void {
  cells.forEach((cell, i) => {
    const ch = word[i] ?? ' ';
    cell.dataset.ch = ch;
    cell.querySelectorAll('b').forEach((b) => {
      b.textContent = text(ch);
    });
  });
}

function half(cls: string, ch: string): HTMLElement {
  const h = document.createElement('span');
  h.className = `h ${cls}`;
  const b = document.createElement('b');
  b.textContent = text(ch);
  h.appendChild(b);
  return h;
}

async function flipOnce(cell: HTMLElement, next: string, half_ms: number, cancelled: () => boolean): Promise<void> {
  const old = cell.dataset.ch ?? ' ';
  const top = cellOf(cell, 't');
  const bottom = cellOf(cell, 'u');
  if (!top || !bottom || typeof cell.animate !== 'function') {
    setWord([cell], next);
    return;
  }
  const falling = half('ft', old);
  const landing = half('fb', next);
  cell.append(falling, landing);
  landing.hidden = true;
  top.querySelector('b')!.textContent = text(next);
  try {
    const fall = falling.animate(
      [{ transform: 'perspective(420px) rotateX(0deg)' }, { transform: 'perspective(420px) rotateX(-90deg)' }],
      { duration: half_ms, easing: 'ease-in', fill: 'forwards' },
    );
    await fall.finished;
    if (cancelled()) return;
    falling.hidden = true;
    landing.hidden = false;
    const land = landing.animate(
      [{ transform: 'perspective(420px) rotateX(90deg)' }, { transform: 'perspective(420px) rotateX(0deg)' }],
      {
        duration: half_ms,
        easing: 'cubic-bezier(.3,1.5,.6,1)',
        fill: 'forwards',
      },
    );
    await land.finished;
  } catch {
    // An animation cancelled by a replay or a motion change rejects its `finished` promise.
  } finally {
    falling.remove();
    landing.remove();
    if (!cancelled()) setWord([cell], next);
  }
}

const wait = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));

/**
 * Flip `cells` from `from` to `to`. Resolves when the last flap has landed. `cancelled()` is polled between
 * steps; a cancelled run leaves the cells for the caller to reset.
 */
export async function playWord(
  cells: readonly HTMLElement[],
  from: string,
  to: string,
  cancelled: () => boolean,
  opts: FlapOptions = DEFAULT_FLAP,
): Promise<void> {
  const plan = planWord(from, to, opts);
  await Promise.all(
    plan.map(async (p) => {
      const cell = cells[p.index];
      if (!cell) return;
      await wait(p.delay);
      for (const ch of p.chars) {
        if (cancelled()) return;
        await flipOnce(cell, ch, opts.half, cancelled);
      }
    }),
  );
}
