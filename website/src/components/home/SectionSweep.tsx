'use client';

import { useEffect } from 'react';
import { readMotion } from '@/lib/prefs';

const CW = 12;
const CH = 22;
const GLYPHS = '01<>/=+-_';

/** Cheap deterministic noise in 0..1 for a cell and a time step. */
function noise(x: number, y: number, k: number): number {
  let h = (x * 374761393 + y * 668265263 + k * 2147483647) | 0;
  h = Math.imul(h ^ (h >>> 13), 1274126177);
  return ((h ^ (h >>> 16)) >>> 0) / 4294967295;
}

/**
 * A band of code characters crosses the screen on a diagonal as the next section rises into view. Its position is the
 * scroll position itself (the same mapping in both directions), so scrolling slowly drags it slowly and scrolling back
 * takes it back. One canvas over the page, drawn only on frames where the scroll position changed, never in the way
 * of the pointer, and not at all with motion off or reduced motion.
 */
export function SectionSweep() {
  useEffect(() => {
    if (readMotion() === 'off') return;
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
    const mono = getComputedStyle(document.documentElement).getPropertyValue('--mono') || 'monospace';
    let secs: HTMLElement[] = [];
    let W = 0;
    let H = 0;
    let dpr = 1;
    let raf = 0;
    let shown = false;
    let lastKey = '';
    let clipped: HTMLElement | null = null;
    const unclip = () => {
      if (clipped) clipped.style.clipPath = '';
      clipped = null;
    };

    const size = () => {
      dpr = Math.min(window.devicePixelRatio || 1, 1.5);
      W = window.innerWidth;
      H = window.innerHeight;
      canvas.width = Math.round(W * dpr);
      canvas.height = Math.round(H * dpr);
      lastKey = '';
    };

    const draw = () => {
      raf = 0;
      // Motion turned off while the page is open: undo everything and stay quiet.
      if (readMotion() === 'off') {
        unclip();
        if (shown) ctx.clearRect(0, 0, W, H);
        shown = false;
        lastKey = '';
        return;
      }
      // The section whose top is climbing through the screen; p runs 0 (top at the bottom edge) to 1 (a quarter down).
      let p = 0;
      let seed = 0;
      let sec: HTMLElement | null = null;
      let top = 0;
      let hgt = 0;
      for (let i = 1; i < secs.length; i++) {
        // A section that holds keyboard focus is never clipped: the focused control must stay visible (WCAG 2.4.11).
        if (secs[i]!.contains(document.activeElement) && document.activeElement !== document.body) continue;
        const rc = secs[i]!.getBoundingClientRect();
        // The wipe ends a quarter of the way down, or where the section's top rests at the end of the page if that is
        // lower, so the last section always finishes. Too little travel to wipe at all means no wipe.
        const rest = rc.top + (document.documentElement.scrollHeight - H - scrollY);
        const span = H - Math.max(H * 0.25, rest);
        if (span < H * 0.25) continue;
        const q = (H - rc.top) / span;
        if (q > 0 && q < 1) {
          p = q;
          seed = i;
          sec = secs[i]!;
          top = rc.top;
          hgt = rc.height;
        }
      }
      const key = `${seed}|${p.toFixed(3)}|${W}|${H}`;
      if (key === lastKey) return;
      lastKey = key;
      if (p === 0 || !sec) {
        unclip();
        if (shown) ctx.clearRect(0, 0, W, H);
        shown = false;
        return;
      }
      shown = true;
      const bg = getComputedStyle(document.body).backgroundColor.match(/\d+/g)?.map(Number) ?? [0, 0, 0];
      const light = (bg[0]! + bg[1]! + bg[2]!) / 3 > 128;
      const cols = Math.ceil(W / CW);
      const rows = Math.ceil(H / CH);
      const slope = 1.4;
      const reach = W + H * slope;
      const band = Math.max(220, reach * 0.16);
      const eased = p * p * (3 - 2 * p);
      const front = eased * (reach + band * 2) - band;
      // The incoming section is revealed behind the band, on the same diagonal (x + slope * y <= front).
      if (clipped && clipped !== sec) unclip();
      const x0 = front - slope * top;
      const x1 = front - slope * (top + hgt);
      sec.style.clipPath = `polygon(${-W}px 0, ${x0}px 0, ${x1}px ${hgt}px, ${-W}px ${hgt}px)`;
      clipped = sec;
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      ctx.clearRect(0, 0, W, H);
      ctx.save();
      ctx.beginPath();
      ctx.rect(0, Math.max(0, top), W, H); // the band lives only inside the incoming section
      ctx.clip();
      ctx.font = `600 16px ${mono}`;
      ctx.textBaseline = 'middle';
      ctx.textAlign = 'center';
      const k = Math.floor(p * 30) + seed * 7;
      for (let r = 0; r < rows; r++) {
        for (let c = 0; c < cols; c++) {
          const x = c * CW;
          const y = r * CH;
          const u = x + (H - y) * -slope + H * slope;
          const d = (front - u) / band;
          if (d < 0 || d > 1) continue;
          const lead = 1 - d;
          if (noise(c, r, 1) > lead * 1.15) continue;
          const a = Math.max(0, Math.min(1, lead));
          ctx.fillStyle = light ? `rgba(37, 99, 235, ${0.16 * a})` : `rgba(88, 124, 224, ${0.5 * a})`;
          ctx.fillRect(x, y, CW, CH);
          ctx.fillStyle = light ? `rgba(23, 37, 100, ${0.45 + 0.55 * a})` : `rgba(236, 240, 255, ${0.35 + 0.65 * a})`;
          const g = GLYPHS[Math.floor(noise(c, r, k) * GLYPHS.length)] ?? '0';
          ctx.fillText(g, x + CW / 2, y + CH / 2 + 1);
        }
      }
      ctx.restore();
    };
    const schedule = () => {
      if (!raf) raf = requestAnimationFrame(draw);
    };
    const measure = () => {
      secs = Array.from(document.querySelectorAll<HTMLElement>('main section[id]'));
      size();
    };
    // Nothing is drawn until the page scrolls or resizes: a page that opens at the top has no wipe to show (idle = zero frames).
    const onResize = () => {
      measure();
      schedule();
    };
    measure();
    if (scrollY > 0) schedule();
    addEventListener('scroll', schedule, { passive: true });
    addEventListener('resize', onResize);
    addEventListener('focusin', schedule);
    addEventListener('focusout', schedule);
    return () => {
      cancelAnimationFrame(raf);
      unclip();
      removeEventListener('scroll', schedule);
      removeEventListener('resize', onResize);
      removeEventListener('focusin', schedule);
      removeEventListener('focusout', schedule);
      canvas.remove();
    };
  }, []);
  return null;
}
