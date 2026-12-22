// Lazy chunk: the animated layer of "Everything is an action". It draws the routes scene (cells.ts) with WebGL2
// into a canvas laid over the server-rendered diagram, driven by how far the section has scrolled, with the
// pointer lighting the cells under it. Frames are drawn only while the scroll position eases toward its target,
// when the pointer moves to another cell, and on resize; at rest no requestAnimationFrame is pending. Nothing is
// drawn while the section is off screen or the tab is hidden. A lost context hands back to the static diagram.
import { Buf, compose, progress, region, routes, unpinnedProgress, type Layout } from './cells';
import { CellGL, makeAtlas } from './gl';

export type StageOptions = {
  /** The tall section whose scroll position drives the scene. */
  section: HTMLElement;
  /** The sticky element inside the section: when it is not sticky (phones) the panel's own position drives the scene. */
  pin: HTMLElement;
  /** The panel the canvas fills (its size is the canvas size). */
  panel: HTMLElement;
  canvas: HTMLCanvasElement;
  onDrawn: () => void;
  onLost: () => void;
};

const SMOOTH = 0.2;

export class ActionStage {
  private gl: CellGL | null;
  private bufs: Buf[] = [];
  private layout: Layout | null = null;
  private dpr = 1;
  private target = 0;
  private smooth = 0;
  private ptr: [number, number] | null = null;
  private raf = 0;
  private dirty = true;
  private visible = false;
  private lastKey = '';
  private disposed = false;
  private drawn = false;
  private readonly io: IntersectionObserver | null;
  private readonly ro: ResizeObserver | null;
  private resizeTimer = 0;

  constructor(private readonly o: StageOptions) {
    this.gl = new CellGL(o.canvas);
    o.canvas.addEventListener('webglcontextlost', this.onLost);
    this.smooth = this.target = window.scrollY;
    this.relayout();
    o.panel.addEventListener('pointermove', this.onMove, { passive: true });
    o.panel.addEventListener('pointerleave', this.onLeave);
    document.addEventListener('visibilitychange', this.onVisibility);
    this.io =
      typeof IntersectionObserver === 'undefined'
        ? null
        : new IntersectionObserver((entries) => {
            this.setVisible(entries.some((e) => e.isIntersecting));
          });
    this.io?.observe(o.section);
    this.ro =
      typeof ResizeObserver === 'undefined'
        ? null
        : new ResizeObserver(() => {
            window.clearTimeout(this.resizeTimer);
            this.resizeTimer = window.setTimeout(() => this.relayout(), 120);
          });
    this.ro?.observe(o.panel);
    if (!this.io) this.setVisible(true);
  }

  private setVisible(v: boolean): void {
    const now = v && !document.hidden;
    if (now === this.visible) return;
    this.visible = now;
    if (now) {
      window.addEventListener('scroll', this.onScroll, { passive: true });
      this.target = window.scrollY;
      this.smooth = this.target;
      this.dirty = true;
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
  private readonly onLost = (): void => {
    if (this.disposed) return;
    this.o.onLost();
  };

  private readonly onScroll = (): void => {
    this.target = window.scrollY;
    this.schedule();
  };

  private readonly onMove = (e: PointerEvent): void => {
    if (e.pointerType === 'touch' || !this.gl || !this.layout) return;
    const r = this.o.canvas.getBoundingClientRect();
    const cx = Math.floor(((e.clientX - r.left) * this.dpr) / (this.layout.cw * this.dpr));
    const cy = Math.floor(((e.clientY - r.top) * this.dpr) / (this.layout.ch * this.dpr));
    if (!this.ptr || this.ptr[0] !== cx || this.ptr[1] !== cy) {
      this.ptr = [cx, cy];
      this.dirty = true;
      this.schedule();
    }
  };
  private readonly onLeave = (): void => {
    if (!this.ptr) return;
    this.ptr = null;
    this.dirty = true;
    this.schedule();
  };

  private schedule(): void {
    if (this.disposed || !this.visible || this.raf) return;
    this.raf = requestAnimationFrame(this.frame);
  }

  private relayout(): void {
    const gl = this.gl;
    if (!gl || this.disposed) return;
    const { canvas, panel } = this.o;
    const coarse = matchMedia('(pointer: coarse)').matches;
    this.dpr = Math.min(window.devicePixelRatio || 1, coarse ? 1.5 : 2);
    const w = panel.clientWidth;
    const h = panel.clientHeight;
    if (w < 1 || h < 1) return;
    const atlas = makeAtlas(this.dpr, w < 480 ? 12 : 14, Math.min(2048, gl.maxTexture));
    gl.setAtlas(atlas);
    gl.size(w, h, this.dpr);
    this.layout = {
      cols: gl.cols,
      rows: gl.rows,
      cw: atlas.cw / this.dpr,
      ch: atlas.ch / this.dpr,
      R: region(gl.cols, gl.rows),
    };
    this.bufs = [0, 1, 2].map(() => new Buf(gl.cols, gl.rows));
    canvas.dataset.cols = String(gl.cols);
    this.lastKey = '';
    this.dirty = true;
    this.schedule();
  }

  private readonly frame = (): void => {
    this.raf = 0;
    if (this.disposed || !this.visible) return;
    this.smooth += (this.target - this.smooth) * SMOOTH;
    if (Math.abs(this.target - this.smooth) < 0.4) this.smooth = this.target;
    this.dirty = false;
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
      : unpinnedProgress(this.o.panel.getBoundingClientRect().top + lag, window.innerHeight);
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

  /** Test hook: how many frames are pending (0 at rest). */
  get pending(): boolean {
    return this.raf !== 0;
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.o.canvas.removeEventListener('webglcontextlost', this.onLost);
    window.removeEventListener('scroll', this.onScroll);
    this.o.panel.removeEventListener('pointermove', this.onMove);
    this.o.panel.removeEventListener('pointerleave', this.onLeave);
    document.removeEventListener('visibilitychange', this.onVisibility);
    this.io?.disconnect();
    this.ro?.disconnect();
    window.clearTimeout(this.resizeTimer);
    if (this.raf) cancelAnimationFrame(this.raf);
    this.raf = 0;
    this.gl?.dispose();
    this.gl = null;
    this.bufs = [];
  }
}

