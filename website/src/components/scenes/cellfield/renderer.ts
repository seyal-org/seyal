// CellFieldRenderer: framework-free WebGL2 renderer for the home hero. A cell buffer (glyph id,
// foreground, background) is written on the CPU and uploaded as three small textures; one full-screen
// triangle and a fragment shader draw the cell grid from the glyph atlas. Frames are drawn only when
// something changed: the 3.2 s intro, a pointer moving to another cell, a resize. At idle no requestAnimationFrame
// callback is pending and nothing is drawn.
import styles from '../Hero.module.css';
import type { LangEntry } from '@site/langs.ts';
import { atlasFits, ATLAS_MAX, atlasKey, makeAtlas, SANS, TCOLS, type Atlas, type Script } from './atlas';
import { dprCap, heroProfile } from './decide';
import { makeMask } from './mask';
import { C, clamp } from './palette';
import { Buf, paintHero, scriptOrder, tint, type HeroInput } from './scene';

const VS = `#version 300 es
void main(){vec2 p=vec2(float((gl_VertexID<<1)&2),float(gl_VertexID&2));gl_Position=vec4(p*2.-1.,0.,1.);}`;
const FS = `#version 300 es
precision highp float; precision highp sampler2D;
uniform vec2 uRes; uniform vec2 uCell; uniform ivec2 uGrid; uniform vec3 uBase; uniform vec2 uAtlasGrid;
uniform sampler2D uFg; uniform sampler2D uBg; uniform sampler2D uGl; uniform sampler2D uAtlas;
out vec4 o;
void main(){
  vec2 p=vec2(gl_FragCoord.x,uRes.y-gl_FragCoord.y);
  vec2 cf=p/uCell; ivec2 c=ivec2(floor(cf)); vec2 lp=fract(cf);
  if(c.x>=uGrid.x||c.y>=uGrid.y){o=vec4(uBase,1.);return;}
  vec4 fg=texelFetch(uFg,c,0); vec4 bg=texelFetch(uBg,c,0);
  vec2 gv=texelFetch(uGl,c,0).rg*255.;
  float gi=floor(gv.x+.5)+256.*floor(gv.y+.5);
  float a=texture(uAtlas,(vec2(mod(gi,uAtlasGrid.x),floor(gi/uAtlasGrid.x))+lp)/uAtlasGrid).a;
  vec3 col=mix(bg.rgb,fg.rgb,a);
  o=vec4(col*bg.a,bg.a);
}`;

const INTRO_MS = 3200;
const TOUCH_HOLD_MS = 1800;
const RESIZE_DEBOUNCE_MS = 100;

export type RendererOptions = {
  /** The terminal body; the canvas fills it. */
  host: HTMLElement;
  canvas: HTMLCanvasElement;
  /** Tooltip element (positioned and filled here), or null. */
  tip: HTMLElement | null;
  langs: readonly LangEntry[];
  motion: 'on' | 'off';
  /** Called once when the GL context is lost; the caller shows the static layer. */
  onLost: () => void;
  /** Called once after the first frame is on the canvas; the caller then hides the static layer. */
  onDrawn?: () => void;
};

export class CellFieldRenderer {
  private readonly o: RendererOptions;
  private readonly gl: WebGL2RenderingContext;
  private readonly prog!: WebGLProgram;
  private readonly tex: WebGLTexture[] = [];
  private readonly uni = new Map<string, WebGLUniformLocation | null>();
  private readonly ro: ResizeObserver;
  private readonly io: IntersectionObserver | null;
  private atlas: Atlas | null = null;
  private input: HeroInput | null = null;
  private buf: Buf | null = null;
  private motion: 'on' | 'off';
  private raf = 0;
  private resizeTimer = 0;
  private touchTimer = 0;
  private visible = true;
  private disposed = false;
  private lost = false;
  private t0 = 0;
  private introDone = false;
  private q = 1;
  private drawnKey = '';
  private hp: [number, number] | null = null;
  private tick = 0;
  private hovered: Script | null = null;
  private pc: [number, number] | null = null;
  private lastSize = '';
  private shown = false;
  private dpr = 1;
  private dprQuery: MediaQueryList | null = null;
  private maxTexture = 2048;

  constructor(options: RendererOptions) {
    this.o = options;
    this.motion = options.motion;
    const gl = options.canvas.getContext('webgl2', { alpha: false, antialias: false, depth: false, stencil: false });
    if (!gl) throw new Error('WebGL2 is unavailable');
    this.gl = gl;
    this.maxTexture = Math.min(ATLAS_MAX, Number(gl.getParameter(gl.MAX_TEXTURE_SIZE)) || ATLAS_MAX);
    this.ro = new ResizeObserver(() => this.onResize());
    this.io = typeof IntersectionObserver === 'undefined' ? null : new IntersectionObserver((e) => this.onVisible(e), { threshold: 0 });
    try {
      this.prog = this.program();
      gl.useProgram(this.prog);
      gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
      gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
      for (let unit = 0; unit < 4; unit++) this.tex.push(this.texture(unit));
      ['uFg', 'uBg', 'uGl', 'uAtlas'].forEach((n, i) => gl.uniform1i(this.u(n), i));
      gl.bindVertexArray(gl.createVertexArray());
      // The context-lost event is not cancelled: the context is not restored, the static word takes over.
      options.canvas.addEventListener('webglcontextlost', this.onContextLost);
      options.host.addEventListener('pointermove', this.onMove, { passive: true });
      options.host.addEventListener('pointerdown', this.onDown, { passive: true });
      options.host.addEventListener('pointerleave', this.onLeave);
      options.host.addEventListener('pointercancel', this.onLeave);
      window.addEventListener('scroll', this.onScroll, { passive: true });
      this.watchDpr();
    } catch (e) {
      // Nothing may outlive a failed construction: observers, listeners and the GL context all go.
      this.dispose();
      throw e;
    }
    // Test hook: lets the e2e silhouette check read the mask and grid. Set only by the tests.
    if ((window as unknown as { __cellfieldDebug?: unknown }).__cellfieldDebug === true) (window as unknown as { __cellfield: unknown }).__cellfield = this;
  }

  /**
   * Layout, first frame and observers, in separate tasks. The constructor above (shader compile and link) is one task, the
   * glyph atlas another and the mask a third, so no single task blocks the main thread for long (Total Blocking Time).
   * A failure disposes everything and rethrows, as the constructor does.
   */
  async start(yieldToMain: () => Promise<void>): Promise<void> {
    try {
      await yieldToMain();
      if (this.disposed || this.lost) return;
      const plan = this.layoutAtlas();
      await yieldToMain();
      if (this.disposed || this.lost) return;
      if (plan) this.layoutGrid(plan);
      this.startIntro();
      this.ro.observe(this.o.host);
      this.io?.observe(this.o.host);
    } catch (e) {
      this.dispose();
      throw e;
    }
  }

  /** Switch between the animated and the still final frame without reloading. */
  setMotion(motion: 'on' | 'off'): void {
    if (this.disposed || motion === this.motion) return;
    this.motion = motion;
    if (motion === 'off') {
      this.q = 1;
      this.introDone = true;
      this.clearPointer();
      this.o.host.dataset.heroState = 'idle';
    } else if (!this.introDone) this.startIntro();
    this.schedule();
  }

  /** Mask and grid of the current layout (read by tests). */
  inspect(): { cols: number; rows: number; cw: number; ch: number; dpr: number; cov: number[] } | null {
    if (!this.atlas || !this.input) return null;
    return { cols: this.input.mask.cols, rows: this.input.mask.rows, cw: this.atlas.cw, ch: this.atlas.ch, dpr: this.dpr, cov: Array.from(this.input.mask.cov) };
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    cancelAnimationFrame(this.raf);
    clearTimeout(this.resizeTimer);
    clearTimeout(this.touchTimer);
    this.ro.disconnect();
    this.io?.disconnect();
    const { host, canvas } = this.o;
    host.removeEventListener('pointermove', this.onMove);
    host.removeEventListener('pointerdown', this.onDown);
    host.removeEventListener('pointerleave', this.onLeave);
    host.removeEventListener('pointercancel', this.onLeave);
    canvas.removeEventListener('webglcontextlost', this.onContextLost);
    window.removeEventListener('scroll', this.onScroll);
    this.dprQuery?.removeEventListener('change', this.onDprChange);
    this.dprQuery = null;
    this.showTip(null);
    if (!this.lost) {
      const gl = this.gl;
      this.tex.forEach((t) => gl.deleteTexture(t));
      if (this.prog) gl.deleteProgram(this.prog);
      gl.getExtension('WEBGL_lose_context')?.loseContext();
    }
    delete host.dataset.heroState;
  }

  // ---- GL setup ----
  private program(): WebGLProgram {
    const gl = this.gl;
    const sh = (type: number, src: string) => {
      const s = gl.createShader(type);
      if (!s) throw new Error('createShader failed');
      gl.shaderSource(s, src);
      gl.compileShader(s);
      if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(s) ?? 'shader error');
      return s;
    };
    const p = gl.createProgram();
    gl.attachShader(p, sh(gl.VERTEX_SHADER, VS));
    gl.attachShader(p, sh(gl.FRAGMENT_SHADER, FS));
    gl.linkProgram(p);
    if (!gl.getProgramParameter(p, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(p) ?? 'link error');
    return p;
  }
  private u(name: string): WebGLUniformLocation | null {
    if (!this.uni.has(name)) this.uni.set(name, this.gl.getUniformLocation(this.prog, name));
    return this.uni.get(name) ?? null;
  }
  private texture(unit: number): WebGLTexture {
    const gl = this.gl;
    const t = gl.createTexture();
    gl.activeTexture(gl.TEXTURE0 + unit);
    gl.bindTexture(gl.TEXTURE_2D, t);
    for (const [k, v] of [
      [gl.TEXTURE_MIN_FILTER, gl.NEAREST],
      [gl.TEXTURE_MAG_FILTER, gl.NEAREST],
      [gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE],
      [gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE],
    ] as const) gl.texParameteri(gl.TEXTURE_2D, k, v);
    return t;
  }

  // ---- layout ----
  private layout(): void {
    const plan = this.layoutAtlas();
    if (plan) this.layoutGrid(plan);
  }
  /** First half of a layout: measures the host and builds and uploads the glyph atlas (null: nothing to lay out). */
  private layoutAtlas(): { w: number; h: number; profile: ReturnType<typeof heroProfile> } | null {
    if (this.disposed || this.lost) return null;
    const { host } = this.o;
    const w = host.clientWidth;
    const h = host.clientHeight;
    if (w < 2 || h < 2) return null;
    const coarse = matchMedia('(pointer: coarse)').matches;
    this.dpr = Math.min(window.devicePixelRatio || 1, dprCap(coarse));
    const profile = heroProfile(window.innerWidth, window.innerHeight, coarse);
    const fontPx = profile.fontPx;
    const line = 1.02;
    const wanted = atlasKey({ dpr: this.dpr, fontPx, lineHeight: line, langs: this.o.langs });
    if (this.atlas?.key !== wanted) {
      const atlas = makeAtlas(this.o.langs, this.dpr, fontPx, line);
      if (!atlasFits(atlas.canvas.width, atlas.canvas.height, this.maxTexture)) {
        throw new Error(`glyph atlas ${atlas.canvas.width}x${atlas.canvas.height} exceeds the ${this.maxTexture} px limit`);
      }
      tint(atlas.scripts);
      this.atlas = atlas;
      this.uploadAtlas(atlas);
    }
    return { w, h, profile };
  }
  /** Second half: canvas size, cell buffer and the word mask. */
  private layoutGrid({ w, h, profile }: { w: number; h: number; profile: ReturnType<typeof heroProfile> }): void {
    const { canvas } = this.o;
    const atlas = this.atlas;
    if (!atlas) return;
    canvas.width = Math.max(1, Math.round(w * this.dpr));
    canvas.height = Math.max(1, Math.round(h * this.dpr));
    // Show the backing store 1:1: a CSS box a fraction of a pixel off would resample (blur) every cell edge.
    // The strip left over is under a pixel and has the terminal's own colour.
    canvas.style.width = `${canvas.width / this.dpr}px`;
    canvas.style.height = `${canvas.height / this.dpr}px`;
    this.gl.viewport(0, 0, canvas.width, canvas.height);
    const cols = Math.ceil(canvas.width / atlas.cw);
    const rows = Math.ceil(canvas.height / atlas.ch);
    this.buf = new Buf(cols, rows);
    this.input = {
      mask: makeMask(cols, rows, atlas.cw, atlas.ch, 'Seyal', 1, SANS, profile),
      scripts: atlas.scripts,
      order: scriptOrder(atlas.scripts),
      cw: atlas.cw / this.dpr,
      ch: atlas.ch / this.dpr,
      radius: profile.radius,
      silhouette: profile.silhouette,
      hp: this.hp,
      tick: this.tick,
    };
    this.lastSize = `${w}x${h}`;
    this.drawnKey = '';
    this.schedule();
  }
  /** Layout after construction: a failure here (atlas too large, no 2d canvas) hands over to the static word. */
  private relayout(): void {
    try {
      this.layout();
    } catch (e) {
      console.info('Hero canvas stopped, the static word is shown:', e instanceof Error ? e.message : e);
      this.dispose();
      this.o.onLost();
    }
  }
  /** The window moved to a screen with another pixel ratio (or the browser zoom changed). */
  private watchDpr(): void {
    this.dprQuery?.removeEventListener('change', this.onDprChange);
    this.dprQuery = matchMedia(`(resolution: ${window.devicePixelRatio || 1}dppx)`);
    this.dprQuery.addEventListener('change', this.onDprChange);
  }
  private readonly onDprChange = (): void => {
    if (this.disposed) return;
    this.watchDpr();
    this.lastSize = '';
    clearTimeout(this.resizeTimer);
    this.resizeTimer = window.setTimeout(() => this.relayout(), RESIZE_DEBOUNCE_MS);
  };
  private readonly onScroll = (): void => {
    if (this.hp || this.pc) this.clearPointer();
  };
  private uploadAtlas(a: Atlas): void {
    const gl = this.gl;
    gl.activeTexture(gl.TEXTURE3);
    gl.bindTexture(gl.TEXTURE_2D, this.tex[3] ?? null);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, a.canvas);
  }

  // ---- frames ----
  private startIntro(): void {
    if (this.motion === 'off') {
      this.q = 1;
      this.introDone = true;
      this.o.host.dataset.heroState = 'idle';
      return;
    }
    this.t0 = performance.now();
    this.q = 0;
    this.introDone = false;
    this.o.host.dataset.heroState = 'intro';
  }
  private schedule(): void {
    if (this.disposed || this.lost || this.raf || !this.visible) return;
    this.raf = requestAnimationFrame(() => this.frame());
  }
  private frame(): void {
    this.raf = 0;
    if (this.disposed || this.lost || !this.visible) return;
    if (!this.introDone) {
      this.q = clamp((performance.now() - this.t0) / INTRO_MS);
      if (this.q >= 1) {
        this.introDone = true;
        this.o.host.dataset.heroState = 'idle';
      }
    }
    this.draw();
    if (!this.introDone) this.schedule();
  }
  private draw(): void {
    const { buf, input, atlas } = this;
    if (!buf || !input || !atlas) return;
    const hp = this.motion === 'on' ? this.hp : null;
    const key = `${this.q.toFixed(3)}|${hp}|${this.tick}|${buf.c}|${buf.r}`;
    if (key === this.drawnKey) return;
    this.drawnKey = key;
    input.hp = hp;
    input.tick = this.tick;
    const { hovered } = paintHero(buf, this.q, input);
    this.upload(buf, atlas);
    if (!this.shown) {
      this.shown = true;
      this.o.onDrawn?.();
    }
    if (hovered !== this.hovered) {
      this.hovered = hovered;
      this.showTip(hovered);
    }
  }
  private upload(buf: Buf, atlas: Atlas): void {
    const gl = this.gl;
    const up = (unit: number, fmt: number, ifmt: number, data: Uint8Array) => {
      gl.activeTexture(gl.TEXTURE0 + unit);
      gl.bindTexture(gl.TEXTURE_2D, this.tex[unit] ?? null);
      gl.texImage2D(gl.TEXTURE_2D, 0, ifmt, buf.c, buf.r, 0, fmt, gl.UNSIGNED_BYTE, data);
    };
    up(0, gl.RGBA, gl.RGBA8, buf.fg);
    up(1, gl.RGBA, gl.RGBA8, buf.bg);
    up(2, gl.RG, gl.RG8, new Uint8Array(buf.g.buffer, buf.g.byteOffset, buf.g.byteLength));
    gl.uniform2f(this.u('uRes'), this.o.canvas.width, this.o.canvas.height);
    gl.uniform2f(this.u('uCell'), atlas.cw, atlas.ch);
    gl.uniform2i(this.u('uGrid'), buf.c, buf.r);
    gl.uniform2f(this.u('uAtlasGrid'), TCOLS, atlas.rows);
    gl.uniform3f(this.u('uBase'), C.panel[0] / 255, C.panel[1] / 255, C.panel[2] / 255);
    gl.clearColor(0, 0, 0, 0);
    gl.clear(gl.COLOR_BUFFER_BIT);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
  }

  // ---- events ----
  private readonly onContextLost = (): void => {
    this.lost = true;
    cancelAnimationFrame(this.raf);
    this.raf = 0;
    this.o.onLost();
  };
  private onResize(): void {
    const { host } = this.o;
    if (`${host.clientWidth}x${host.clientHeight}` === this.lastSize) return;
    clearTimeout(this.resizeTimer);
    this.resizeTimer = window.setTimeout(() => this.relayout(), RESIZE_DEBOUNCE_MS);
  }
  private onVisible(entries: IntersectionObserverEntry[]): void {
    const last = entries[entries.length - 1];
    if (!last) return;
    this.visible = last.isIntersecting;
    if (this.visible) this.schedule();
  }
  private setPointer(e: PointerEvent): void {
    if (this.motion === 'off' || !this.input) return;
    const r = this.o.canvas.getBoundingClientRect();
    const inside = e.clientX >= r.left && e.clientX < r.right && e.clientY >= r.top && e.clientY < r.bottom;
    const hp: [number, number] | null = inside
      ? [Math.floor((e.clientX - r.left) / this.input.cw), Math.floor((e.clientY - r.top) / this.input.ch)]
      : null;
    this.pc = [e.clientX, e.clientY];
    this.moveTip();
    if (String(hp) !== String(this.hp)) {
      this.hp = hp;
      this.tick++;
      this.schedule();
    }
  }
  private readonly onMove = (e: PointerEvent): void => {
    if (e.pointerType !== 'touch') this.setPointer(e);
  };
  private readonly onDown = (e: PointerEvent): void => {
    if (e.pointerType !== 'touch') return;
    this.setPointer(e);
    clearTimeout(this.touchTimer);
    this.touchTimer = window.setTimeout(() => this.clearPointer(), TOUCH_HOLD_MS);
  };
  private readonly onLeave = (): void => this.clearPointer();
  private clearPointer(): void {
    const had = this.hp !== null;
    this.hp = null;
    this.pc = null;
    this.hovered = null;
    this.showTip(null);
    if (had) this.schedule();
  }

  // ---- lens (ring and label) ----
  private showTip(sc: Script | null): void {
    const tip = this.o.tip;
    if (!tip) return;
    if (!sc || !this.pc) {
      tip.removeAttribute('data-show');
      return;
    }
    let ring = tip.querySelector<HTMLElement>('[data-lens-ring]');
    let label = tip.querySelector<HTMLElement>('[data-lens-label]');
    if (!ring || !label) {
      ring = document.createElement('span');
      ring.dataset.lensRing = '';
      ring.className = styles.ring ?? '';
      label = document.createElement('span');
      label.dataset.lensLabel = '';
      label.className = styles.label ?? '';
      tip.replaceChildren(ring, label);
    }
    const text = document.createElement('b');
    text.lang = sc.lang;
    text.textContent = sc.text;
    const small = document.createElement('small');
    small.textContent = sc.language;
    label.replaceChildren(text, small);
    if (this.input) tip.style.setProperty('--lens-r', `${Math.round(this.input.radius * this.input.ch)}px`);
    tip.setAttribute('data-show', '');
    this.moveTip();
  }
  private moveTip(): void {
    const tip = this.o.tip;
    if (!tip || !this.pc) return;
    tip.style.transform = `translate3d(${this.pc[0]}px, ${this.pc[1]}px, 0)`;
  }
}
