// WebGL2 cell renderer for the action scene: a glyph atlas (2D canvas, system monospace, box drawing drawn
// procedurally), three small textures (glyph, foreground plus glow, background) and one full-screen triangle.
// The fragment shader adds the bloom and the cell-snapped pointer light of the approved prototype.
import { C, GLYPHS, type Buf } from './cells';

const FONT = 'ui-monospace,"SF Mono",SFMono-Regular,Menlo,Monaco,Consolas,monospace';
const PROC = new Set(Array.from('●○▌█░▒▓─│┌┐└┘├┤┬┴┼▪'));
const UP = '│└┘├┤┴┼';
const DN = '│┌┐├┤┬┼';
const LF = '─┐┘┤┬┴┼';
const RT = '─┌└├┬┴┼';

export type Atlas = { cv: HTMLCanvasElement; cw: number; ch: number };

/** Throws if the 2D context is unavailable or the atlas would exceed `maxSize`. */
export function makeAtlas(dpr: number, fsCss: number, maxSize: number): Atlas {
  const fs = Math.round(fsCss * dpr);
  const m = document.createElement('canvas').getContext('2d');
  if (!m) throw new Error('no 2d canvas');
  m.font = `${fs}px ${FONT}`;
  const cw = Math.ceil(m.measureText('M').width);
  const ch = Math.round(fs * 1.32);
  if (cw * 16 > maxSize || ch * 16 > maxSize) throw new Error('atlas too large for this GPU');
  const cv = document.createElement('canvas');
  cv.width = cw * 16;
  cv.height = ch * 16;
  const g = cv.getContext('2d');
  if (!g) throw new Error('no 2d canvas');
  g.font = `${fs}px ${FONT}`;
  g.textBaseline = 'alphabetic';
  g.textAlign = 'center';
  g.fillStyle = '#fff';
  const t = Math.max(1, Math.round(dpr));
  const cx2 = Math.floor(cw / 2);
  const cy2 = Math.floor(ch / 2);
  GLYPHS.forEach((c, i) => {
    const x = (i % 16) * cw;
    const y = Math.floor(i / 16) * ch;
    g.save();
    g.beginPath();
    g.rect(x, y, cw, ch);
    g.clip();
    if (PROC.has(c)) {
      const h = (rx: number, ry: number, rw: number, rh: number, a = 1) => {
        g.globalAlpha = a;
        g.fillRect(x + rx, y + ry, rw, rh);
        g.globalAlpha = 1;
      };
      if ('─│┌┐└┘├┤┬┴┼'.includes(c)) {
        if (UP.includes(c)) h(cx2 - Math.floor(t / 2), 0, t, cy2 + t);
        if (DN.includes(c)) h(cx2 - Math.floor(t / 2), cy2, t, ch - cy2);
        if (LF.includes(c)) h(0, cy2 - Math.floor(t / 2), cx2 + t, t);
        if (RT.includes(c)) h(cx2, cy2 - Math.floor(t / 2), cw - cx2, t);
      } else if (c === '█') h(0, 0, cw, ch);
      else if (c === '▌') h(0, 0, Math.floor(cw / 2), ch);
      else if (c === '░') h(0, 0, cw, ch, 0.25);
      else if (c === '▒') h(0, 0, cw, ch, 0.5);
      else if (c === '▓') h(0, 0, cw, ch, 0.75);
      else if (c === '▪') h(cx2 - 2 * t, cy2 - 2 * t, 4 * t, 4 * t);
      else {
        g.beginPath();
        g.arc(x + cx2, y + cy2 + Math.round(fs * 0.02), Math.round(fs * 0.27), 0, 7);
        if (c === '●') g.fill();
        else {
          g.lineWidth = Math.max(1, t * 1.2);
          g.strokeStyle = '#fff';
          g.stroke();
        }
      }
    } else g.fillText(c, x + cx2, y + Math.round(ch * 0.5 + fs * 0.34));
    g.restore();
  });
  return { cv, cw, ch };
}

const VS = `#version 300 es
void main(){vec2 p=vec2(float((gl_VertexID<<1)&2),float(gl_VertexID&2));gl_Position=vec4(p*2.-1.,0.,1.);}`;
const FS = `#version 300 es
precision highp float; precision highp sampler2D;
uniform vec2 uRes; uniform vec2 uCell; uniform ivec2 uGrid; uniform vec2 uPtr; uniform vec3 uBase;
uniform sampler2D uFg; uniform sampler2D uBg; uniform sampler2D uGl; uniform sampler2D uAtlas;
out vec4 o;
void main(){
  vec2 p=vec2(gl_FragCoord.x,uRes.y-gl_FragCoord.y);
  vec2 cf=p/uCell; ivec2 c=ivec2(floor(cf)); vec2 lp=fract(cf);
  if(c.x>=uGrid.x||c.y>=uGrid.y){o=vec4(uBase,1.);return;}
  vec4 fg=texelFetch(uFg,c,0); vec4 bg=texelFetch(uBg,c,0);
  float gi=floor(texelFetch(uGl,c,0).r*255.+.5);
  float a=texture(uAtlas,(vec2(mod(gi,16.),floor(gi/16.))+lp)/16.).a;
  vec3 col=bg.rgb;
  float glow=fg.a;
  if(uPtr.x>=0.){
    vec2 d=(vec2(c)-uPtr)*uCell/uCell.y;
    float l=exp(-dot(d,d)/20.);
    col+=vec3(.035,.06,.12)*l; fg.rgb=mix(fg.rgb,vec3(1.),l*.35*step(.01,a));
    if(c==ivec2(uPtr)){ vec2 e=min(lp,1.-lp)*uCell; if(min(e.x,e.y)<1.2) col=mix(col,vec3(.51,.65,1.),.85); }
  }
  col=mix(col,fg.rgb,a);
  col+=fg.rgb*glow*a*.45;
  vec3 h=vec3(0.);
  for(int dy=-1;dy<=1;dy++)for(int dx=-1;dx<=1;dx++){
    ivec2 n=clamp(c+ivec2(dx,dy),ivec2(0),uGrid-1);
    vec4 f=texelFetch(uFg,n,0);
    if(f.a>.01){vec2 dd=(cf-(vec2(n)+.5))*vec2(uCell.x/uCell.y,1.);h+=f.rgb*f.a*exp(-dot(dd,dd)*1.7);}
  }
  col+=h*.13;
  o=vec4(col*bg.a,bg.a);
}`;

export class CellGL {
  readonly gl: WebGL2RenderingContext;
  cols = 0;
  rows = 0;
  private readonly program: WebGLProgram;
  private readonly shaders: WebGLShader[] = [];
  private readonly textures: WebGLTexture[] = [];
  private readonly vao: WebGLVertexArrayObject | null;
  private atlas: Atlas | null = null;
  private disposed = false;

  constructor(readonly canvas: HTMLCanvasElement) {
    const gl = canvas.getContext('webgl2', { alpha: false, antialias: false, depth: false, stencil: false });
    if (!gl) throw new Error('no webgl2');
    this.gl = gl;
    const compile = (type: number, src: string) => {
      const sh = gl.createShader(type);
      if (!sh) throw new Error('no shader');
      this.shaders.push(sh);
      gl.shaderSource(sh, src);
      gl.compileShader(sh);
      if (!gl.getShaderParameter(sh, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(sh) ?? 'shader');
      return sh;
    };
    const pr = gl.createProgram();
    this.program = pr;
    gl.attachShader(pr, compile(gl.VERTEX_SHADER, VS));
    gl.attachShader(pr, compile(gl.FRAGMENT_SHADER, FS));
    gl.linkProgram(pr);
    if (!gl.getProgramParameter(pr, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(pr) ?? 'link');
    gl.useProgram(pr);
    gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
    gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
    for (let unit = 0; unit < 4; unit++) {
      const t = gl.createTexture();
      this.textures.push(t);
      gl.activeTexture(gl.TEXTURE0 + unit);
      gl.bindTexture(gl.TEXTURE_2D, t);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    }
    ['uFg', 'uBg', 'uGl', 'uAtlas'].forEach((n, i) => gl.uniform1i(gl.getUniformLocation(pr, n), i));
    this.vao = gl.createVertexArray();
    gl.bindVertexArray(this.vao);
  }

  get maxTexture(): number {
    return this.gl.getParameter(this.gl.MAX_TEXTURE_SIZE) as number;
  }

  setAtlas(a: Atlas): void {
    const gl = this.gl;
    this.atlas = a;
    gl.activeTexture(gl.TEXTURE3);
    gl.bindTexture(gl.TEXTURE_2D, this.textures[3] ?? null);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, a.cv);
  }

  size(wCss: number, hCss: number, dpr: number): void {
    if (!this.atlas) return;
    this.canvas.width = Math.max(1, Math.round(wCss * dpr));
    this.canvas.height = Math.max(1, Math.round(hCss * dpr));
    this.cols = Math.ceil(this.canvas.width / this.atlas.cw);
    this.rows = Math.ceil(this.canvas.height / this.atlas.ch);
    this.gl.viewport(0, 0, this.canvas.width, this.canvas.height);
  }

  draw(buf: Buf, ptr: readonly [number, number] | null): void {
    const gl = this.gl;
    const a = this.atlas;
    if (!a || this.disposed) return;
    const pr = this.program;
    const up = (unit: number, fmt: number, ifmt: number, data: Uint8Array) => {
      gl.activeTexture(gl.TEXTURE0 + unit);
      gl.bindTexture(gl.TEXTURE_2D, this.textures[unit] ?? null);
      gl.texImage2D(gl.TEXTURE_2D, 0, ifmt, buf.c, buf.r, 0, fmt, gl.UNSIGNED_BYTE, data);
    };
    up(0, gl.RGBA, gl.RGBA8, buf.fg);
    up(1, gl.RGBA, gl.RGBA8, buf.bg);
    up(2, gl.RED, gl.R8, buf.g);
    gl.uniform2f(gl.getUniformLocation(pr, 'uRes'), this.canvas.width, this.canvas.height);
    gl.uniform2f(gl.getUniformLocation(pr, 'uCell'), a.cw, a.ch);
    gl.uniform2i(gl.getUniformLocation(pr, 'uGrid'), buf.c, buf.r);
    gl.uniform2f(gl.getUniformLocation(pr, 'uPtr'), ptr ? ptr[0] : -1, ptr ? ptr[1] : -1);
    gl.uniform3f(gl.getUniformLocation(pr, 'uBase'), C.bg[0] / 255, C.bg[1] / 255, C.bg[2] / 255);
    gl.clearColor(0, 0, 0, 0);
    gl.clear(gl.COLOR_BUFFER_BIT);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
  }

  /** Frees every GL object and releases the context. */
  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    const gl = this.gl;
    this.textures.forEach((t) => gl.deleteTexture(t));
    this.shaders.forEach((s) => gl.deleteShader(s));
    gl.deleteProgram(this.program);
    if (this.vao) gl.deleteVertexArray(this.vao);
    gl.getExtension('WEBGL_lose_context')?.loseContext();
  }
}
