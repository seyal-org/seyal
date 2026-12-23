'use client';

import { useEffect } from 'react';
import { readMotion } from '@/lib/prefs';

const CW = 12;
const CH = 22;
const GLYPHS = '01<>/=+-_';
const MS = 900;

/** Cheap deterministic noise in 0..1 for a cell and a time step. */
function noise(x: number, y: number, k: number): number {
  let h = (x * 374761393 + y * 668265263 + k * 2147483647) | 0;
  h = Math.imul(h ^ (h >>> 13), 1274126177);
  return ((h ^ (h >>> 16)) >>> 0) / 4294967295;
}

/**
 * A band of code characters crosses the screen on a diagonal when the page moves into a new section, so the change is
 * felt before it is read. One canvas over the page, drawn only while the band moves (nothing runs at idle), never in
 * the way of the pointer, and not at all with motion off or reduced motion.
 */
export function SectionSweep() {
  useEffect(() => {
    if (readMotion() === 'off' || typeof IntersectionObserver === 'undefined') return;
    if (matchMedia('(prefers-reduced-motion: reduce)').matches) return;
    const canvas = document.createElement('canvas');
    canvas.setAttribute('aria-hidden', 'true');
    canvas.style.cssText = 'position:fixed;inset:0;width:100%;height:100%;pointer-events:none;z-index:25;';
    document.body.append(canvas);
    const ctx = canvas.getContext('2d');
    if (!ctx) {
      canvas.remove();
      return;
    }
    let raf = 0;
    let last = '';
    let lastAt = 0;
    let armed = false;
    const mono = getComputedStyle(document.documentElement).getPropertyValue('--mono') || 'monospace';

    const play = () => {
      const dpr = Math.min(window.devicePixelRatio || 1, 1.5);
      const W = window.innerWidth;
      const H = window.innerHeight;
      canvas.width = Math.round(W * dpr);
      canvas.height = Math.round(H * dpr);
      const cols = Math.ceil(W / CW);
      const rows = Math.ceil(H / CH);
      const slope = 1.4;
      const reach = W + H * slope;
      const band = Math.max(220, reach * 0.16);
      const t0 = performance.now();
      cancelAnimationFrame(raf);
      const step = (now: number) => {
        const t = Math.min(1, (now - t0) / MS);
        const eased = t * t * (3 - 2 * t);
        const front = eased * (reach + band * 2) - band;
        ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
        ctx.clearRect(0, 0, W, H);
        ctx.font = `600 16px ${mono}`;
        ctx.textBaseline = 'middle';
        ctx.textAlign = 'center';
        const k = Math.floor(now / 70);
        for (let r = 0; r < rows; r++) {
          for (let c = 0; c < cols; c++) {
            const x = c * CW;
            const y = r * CH;
            // u grows toward the bottom right; the band is the set of cells near the front.
            const u = x + (H - y) * -slope + H * slope;
            const d = (front - u) / band;
            if (d < -0.15 || d > 1) continue;
            const lead = d < 0 ? 1 + d / 0.15 : 1 - d;
            if (noise(c, r, 1) > lead * 1.15) continue;
            const a = Math.max(0, Math.min(1, lead));
            ctx.fillStyle = `rgba(88, 124, 224, ${0.5 * a})`;
            ctx.fillRect(x, y, CW, CH);
            ctx.fillStyle = `rgba(236, 240, 255, ${0.35 + 0.65 * a})`;
            const g = GLYPHS[Math.floor(noise(c, r, k) * GLYPHS.length)] ?? '0';
            ctx.fillText(g, x + CW / 2, y + CH / 2 + 1);
          }
        }
        if (t < 1) raf = requestAnimationFrame(step);
        else ctx.clearRect(0, 0, W, H);
      };
      raf = requestAnimationFrame(step);
    };

    // A section counts as entered when it crosses the middle of the screen.
    const io = new IntersectionObserver(
      (entries) => {
        for (const e of entries) {
          if (!e.isIntersecting) continue;
          const id = (e.target as HTMLElement).id;
          if (id === last) continue;
          last = id;
          const now = performance.now();
          if (!armed || now - lastAt < 1400 || readMotion() === 'off') continue;
          lastAt = now;
          play();
        }
      },
      { rootMargin: '-48% 0px -51% 0px' },
    );
    document.querySelectorAll('main section[id]').forEach((s) => io.observe(s));
    // The first section the page lands on does not play; scrolling does.
    const arm = () => {
      armed = true;
      removeEventListener('scroll', arm);
    };
    addEventListener('scroll', arm, { passive: true });
    return () => {
      cancelAnimationFrame(raf);
      io.disconnect();
      removeEventListener('scroll', arm);
      canvas.remove();
    };
  }, []);
  return null;
}
