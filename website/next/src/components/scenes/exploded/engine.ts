// Lazy chunk: the animated layer of "Close the window". It builds the 3D scene (CSS transforms only) from slices of
// the real capture plus two slabs for the service and the programs, and sets their transforms from the scroll
// position. Work happens in response to scroll while the section is near the screen, in at most one frame per
// event burst, plus the frames it takes the easing to settle; at rest nothing runs. Styles are set through CSSOM
// (the page policy has style-src 'self'). dispose() removes everything it added.
import { CAPTURE, LAYERS, frame, pinnedProgress, unpinnedProgress, clamp } from './exploded-math';
import styles from './Exploded.module.css';

export type ExplodedOptions = {
  section: HTMLElement;
  pin: HTMLElement;
  panel: HTMLElement;
  /** URL of the capture the planes are cut from. */
  src: string;
  /** Called once every plane's image is decoded: the scene may now cover the static diagram. */
  onReady: () => void;
  /** A plane's image could not be loaded: the static diagram stays. */
  onFail: () => void;
};

const el = <K extends keyof HTMLElementTagNameMap>(tag: K, cls?: string, text?: string): HTMLElementTagNameMap[K] => {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text != null) e.textContent = text;
  return e;
};

function slab(kind: string, crumb: string, title: string, chips: readonly string[]): HTMLElement {
  const s = el('div', `${styles.slab} ${kind}`);
  s.append(el('span', styles.crumb, crumb), el('h4', undefined, title));
  const c = el('div', styles.chips);
  for (const t of chips) c.append(el('span', undefined, t));
  s.append(c);
  return s;
}

export function startExploded(o: ExplodedOptions): () => void {
  const { section, pin, panel } = o;
  const root = el('div', styles.scene);
  root.setAttribute('aria-hidden', 'true');
  const cam = el('div', styles.cam);
  const deck = el('div', styles.deck);
  const sgrp = el('div', styles.sgrp);
  const wgrp = el('div', styles.wgrp);
  const ghost = el('div', styles.ghost);
  ghost.append(el('span', undefined, 'Window closed. Programs still running.'));
  const slabs = [
    slab(styles.slabPrograms ?? '', 'Your programs (examples)', 'Shells and what runs in them', ['build', 'tests', 'logs']),
    slab(styles.slabService ?? '', 'Background service', 'Holds your terminals and layout', ['terminals', 'layout']),
  ];
  sgrp.append(...slabs);
  const images: HTMLImageElement[] = [];
  const planes = LAYERS.map((L) => {
    const p = el('div', styles.plane);
    p.style.left = `${(L.r.x / CAPTURE.w) * 100}%`;
    p.style.top = `${(L.r.y / CAPTURE.h) * 100}%`;
    p.style.width = `${(L.r.w / CAPTURE.w) * 100}%`;
    p.style.height = `${(L.r.h / CAPTURE.h) * 100}%`;
    const img = new Image();
    img.alt = '';
    img.decoding = 'async';
    img.src = o.src;
    img.style.width = `${(CAPTURE.w / L.r.w) * 100}%`;
    img.style.left = `${(-L.r.x / L.r.w) * 100}%`;
    img.style.top = `${(-L.r.y / L.r.h) * 100}%`;
    images.push(img);
    p.append(img);
    wgrp.append(p);
    return p;
  });
  deck.append(sgrp, wgrp, ghost);
  cam.append(deck);
  root.append(cam);
  panel.append(root);

  let u = 1;
  let cur = 0;
  let tgt = 0;
  let raf = 0;
  let step = -1;
  let visible = false;

  const pinned = () => getComputedStyle(pin).position === 'sticky';
  const target = (): number => {
    if (document.documentElement.dataset.motion === 'off') return 0.5;
    if (pinned()) {
      const b = section.getBoundingClientRect();
      return pinnedProgress(b.top, b.height, parseFloat(getComputedStyle(pin).top) || 0, pin.offsetHeight);
    }
    return unpinnedProgress(panel.getBoundingClientRect().top, window.innerHeight);
  };
  const draw = (P: number) => {
    const f = frame(P, u, window.innerWidth <= 880);
    cam.style.transform = f.cam;
    wgrp.style.transform = `translateZ(${f.wgrpZ}px)`;
    wgrp.style.opacity = String(f.wgrpOpacity);
    planes.forEach((p, i) => {
      const t = f.planes[i];
      if (t) p.style.transform = `translate3d(${t.x}px, ${t.y}px, ${t.z}px)`;
    });
    slabs.forEach((s, i) => {
      const t = f.slabs[i];
      if (!t) return;
      s.style.opacity = String(t.opacity);
      s.style.transform = `translateZ(${t.z}px) translateY(${t.y}px)`;
    });
    ghost.style.transform = `translateZ(${f.wgrpZ}px)`;
    ghost.style.opacity = String(f.ghostOpacity);
    if (f.step !== step) {
      step = f.step;
      pin.dataset.step = String(step);
    }
  };
  const tick = () => {
    raf = 0;
    tgt = target();
    cur += (tgt - cur) * 0.14;
    if (Math.abs(tgt - cur) < 0.0004) cur = tgt;
    draw(clamp(cur));
    if (cur !== tgt && visible) raf = requestAnimationFrame(tick);
  };
  const kick = () => {
    if (!raf && visible) raf = requestAnimationFrame(tick);
  };
  const layout = () => {
    u = deck.offsetWidth / 1000;
    cur = tgt = target();
    draw(clamp(cur));
  };

  const io = new IntersectionObserver(
    (entries) => {
      const now = entries.some((e) => e.isIntersecting);
      if (now === visible) return;
      visible = now;
      if (now) {
        window.addEventListener('scroll', kick, { passive: true });
        layout();
      } else {
        window.removeEventListener('scroll', kick);
        if (raf) cancelAnimationFrame(raf);
        raf = 0;
      }
    },
    { rootMargin: '100px 0px' },
  );
  io.observe(section);
  window.addEventListener('resize', layout);
  layout();
  let stopped = false;
  void Promise.all(images.map((i) => i.decode().then(() => i.naturalWidth > 0))).then(
    (ok) => {
      if (stopped) return;
      if (ok.every(Boolean)) o.onReady();
      else o.onFail();
    },
    () => {
      if (!stopped) o.onFail();
    },
  );

  return () => {
    stopped = true;
    io.disconnect();
    window.removeEventListener('scroll', kick);
    window.removeEventListener('resize', layout);
    if (raf) cancelAnimationFrame(raf);
    root.remove();
    delete pin.dataset.step;
  };
}
