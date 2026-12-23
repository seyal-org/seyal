// Lazy chunk: the animated layer of "Everything is an action". It draws the routes scene (cells.ts) with WebGL2
// into a canvas that fills the whole stage (full-bleed, behind the words), driven by how far the section has
// scrolled, with the pointer lighting the cells under it anywhere over the section. The canvas is created here for
// every start and removed on dispose, because a context that was released with loseContext() cannot be reused on
// the same element. Frames are drawn only while the scroll position eases toward its target, when the pointer
// moves to another cell, on resize and on a change of device pixel ratio; at rest no requestAnimationFrame is
// pending. Nothing is drawn while the section is off screen or the tab is hidden. A lost context is reported, the
// stage stops drawing, and a restored one is reported so the owner can start a fresh stage.
import { Buf, compose, progress, region, routes, unpinnedProgress, type Layout } from './cells';
import { CellGL, makeAtlas } from './gl';

export type StageOptions = {
  /** The tall wrapper whose scroll position drives the scene; the pointer is followed anywhere over it. */
  section: HTMLElement;
  /** The sticky element inside the wrapper: when it is not sticky (phones) the field's own position drives the scene. */
  pin: HTMLElement;
  /** The element the canvas fills. */
  field: HTMLElement;
  canvasClass: string;
  onDrawn: () => void;
  onLost: () => void;
  onRestored: () => void;
};

const SMOOTH = 0.2;
const WIDE = '(min-width: 900px)';

export class ActionStage {
  private gl: CellGL | null;
  private readonly canvas: HTMLCanvasElement;
  private bufs: Buf[] = [];
  private layout: Layout | null = null;
  private dpr = 1;
  private target = 0;
  private smooth = 0;
  private ptr: [number, number] | null = null;
  private raf = 0;
  private visible = false;
  private lastKey = '';
  private disposed = false;
  private lost = false;
  private drawn = false;
  private readonly io: IntersectionObserver | null;
  private readonly ro: ResizeObserver | null;
  private dprQuery: MediaQueryList | null = null;
  private resizeTimer = 0;

  constructor(private readonly o: StageOptions) {
    this.canvas = document.createElement('canvas');
    this.canvas.className = o.canvasClass;
    this.canvas.setAttribute('aria-hidden', 'true');
    o.field.append(this.canvas);
    try {
      this.gl = new CellGL(this.canvas);
    } catch (e) {
      this.canvas.remove();
      throw e;
    }
    this.canvas.addEventListener('webglcontextlost', this.onLostEvent);
    this.canvas.addEventListener('webglcontextrestored', this.onRestoredEvent);
    this.smooth = this.target = window.scrollY;
    this.relayout();
    o.section.addEventListener('pointermove', this.onMove, { passive: true });
    o.section.addEventListener('pointerleave', this.onLeave);
    document.addEventListener('visibilitychange', this.onVisibility);
    this.watchDpr();
    this.io =
      typeof IntersectionObserver === 'undefined'
        ? null
        : new IntersectionObserver((entries) => this.setVisible(entries.some((e) => e.isIntersecting)));
    this.io?.observe(o.section);
    this.ro =
      typeof ResizeObserver === 'undefined'
        ? null
        : new ResizeObserver(() => {
            window.clearTimeout(this.resizeTimer);
            this.resizeTimer = window.setTimeout(() => this.relayout(), 120);
          });
    this.ro?.observe(o.field);
    if (!this.io) this.setVisible(true);
  }

  private watchDpr(): void {
    this.dprQuery?.removeEventListener('change', this.onDprChange);
    this.dprQuery = matchMedia(`(resolution: ${window.devicePixelRatio || 1}dppx)`);
    this.dprQuery.addEventListener('change', this.onDprChange);
  }
  private readonly onDprChange = (): void => {
    if (this.disposed) return;
    this.watchDpr();
    this.relayout();
  };

  private setVisible(v: boolean): void {
    const now = v && !document.hidden;
    if (now === this.visible) return;
    this.visible = now;
    if (now) {
      window.addEventListener('scroll', this.onScroll, { passive: true });
      this.target = window.scrollY;
      this.smooth = this.target;
      this.lastKey = '';
      this.schedule();
    } else {
      window.removeEventListener('scroll', this.onScroll);
      if (this.raf) cancelAnimationFrame(this.raf);
      this.raf = 0;
    }
  }

  private readonly onVisibility = (): void => this.setVisible(!document.hidden && this.inView());
  private inView(): boolean {
    const r = this.o.section.getBoundingClientRect();
    return r.bottom > 0 && r.top < window.innerHeight;
  }

  private readonly onLostEvent = (e: Event): void => {
    // Cancelling the event lets the browser restore the context later.
    e.preventDefault();
    if (this.disposed || this.lost) return;
    this.lost = true;
    if (this.raf) cancelAnimationFrame(this.raf);
    this.raf = 0;
    this.o.onLost();
  };
  private readonly onRestoredEvent = (): void => {
    if (this.disposed) return;
    this.o.onRestored();
  };

  private readonly onScroll = (): void => {
    this.target = window.scrollY;
    this.schedule();
  };

  private readonly onMove = (e: PointerEvent): void => {
    if (e.pointerType === 'touch' || !this.gl || !this.layout || this.lost) return;
    const r = this.canvas.getBoundingClientRect();
    const cx = Math.floor((e.clientX - r.left) / this.layout.cw);
    const cy = Math.floor((e.clientY - r.top) / this.layout.ch);
    const inside = cx >= 0 && cy >= 0 && cx < this.layout.cols && cy < this.layout.rows;
    const next: [number, number] | null = inside ? [cx, cy] : null;
    if (next?.[0] === this.ptr?.[0] && next?.[1] === this.ptr?.[1]) return;
    this.ptr = next;
    this.schedule();
  };
  private readonly onLeave = (): void => {
    if (!this.ptr) return;
    this.ptr = null;
    this.schedule();
  };

  private schedule(): void {
    if (this.disposed || this.lost || !this.visible || this.raf) return;
    this.raf = requestAnimationFrame(this.frame);
  }

  private relayout(): void {
    const gl = this.gl;
    if (!gl || this.disposed || this.lost) return;
    const coarse = matchMedia('(pointer: coarse)').matches;
    this.dpr = Math.min(window.devicePixelRatio || 1, coarse ? 1.5 : 2);
    const w = this.o.field.clientWidth;
    const h = this.o.field.clientHeight;
    if (w < 1 || h < 1) return;
    let atlas;
    try {
      atlas = makeAtlas(this.dpr, w < 480 ? 12 : 14, Math.min(2048, gl.maxTexture));
    } catch (e) {
      console.info('Action scene stopped, the diagram stays:', e instanceof Error ? e.message : e);
      this.lost = true;
      this.o.onLost();
      return;
    }
    gl.setAtlas(atlas);
    gl.size(w, h, this.dpr);
    const cw = atlas.cw / this.dpr;
    const wide = matchMedia(WIDE).matches;
    const pad = parseFloat(getComputedStyle(this.o.pin).paddingLeft) || 0;
    this.layout = {
      cols: gl.cols,
      rows: gl.rows,
      cw,
      ch: atlas.ch / this.dpr,
      R: region(gl.cols, gl.rows, wide, Math.round(pad / cw)),
    };
    this.bufs = [0, 1, 2].map(() => new Buf(gl.cols, gl.rows));
    this.lastKey = '';
    this.schedule();
  }

  private readonly frame = (): void => {
    this.raf = 0;
    if (this.disposed || this.lost || !this.visible) return;
    this.smooth += (this.target - this.smooth) * SMOOTH;
    if (Math.abs(this.target - this.smooth) < 0.4) this.smooth = this.target;
    this.draw(this.smooth);
    if (this.smooth !== this.target) this.schedule();
  };

  private draw(scrollY: number): void {
    const gl = this.gl;
    const X = this.layout;
    if (!gl || !X || this.bufs.length < 3) return;
    // Tops at the smoothed scroll position (the real tops move with the real scroll).
    const lag = window.scrollY - scrollY;
    const pinned = getComputedStyle(this.o.pin).position === 'sticky';
    const { r, q } = pinned
      ? ((rect) => progress(rect.top + lag, rect.height, window.innerHeight))(this.o.section.getBoundingClientRect())
      : unpinnedProgress(this.o.field.getBoundingClientRect().top + lag, window.innerHeight);
    const key = [r.toFixed(3), q.toFixed(3), this.ptr?.join(','), X.cols, X.rows].join('|');
    if (key === this.lastKey) return;
    this.lastKey = key;
    const [a, b, out] = this.bufs as [Buf, Buf, Buf];
    b.reset(true);
    routes(b, q, X);
    if (r < 1) {
      a.reset(true);
      compose(out, a, b, r, X);
      gl.draw(out, this.ptr);
    } else gl.draw(b, this.ptr);
    if (!this.drawn) {
      this.drawn = true;
      this.o.onDrawn();
    }
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.canvas.removeEventListener('webglcontextlost', this.onLostEvent);
    this.canvas.removeEventListener('webglcontextrestored', this.onRestoredEvent);
    window.removeEventListener('scroll', this.onScroll);
    this.o.section.removeEventListener('pointermove', this.onMove);
    this.o.section.removeEventListener('pointerleave', this.onLeave);
    document.removeEventListener('visibilitychange', this.onVisibility);
    this.dprQuery?.removeEventListener('change', this.onDprChange);
    this.io?.disconnect();
    this.ro?.disconnect();
    window.clearTimeout(this.resizeTimer);
    if (this.raf) cancelAnimationFrame(this.raf);
    this.raf = 0;
    this.gl?.dispose();
    this.gl = null;
    this.bufs = [];
    this.canvas.remove();
  }
}
