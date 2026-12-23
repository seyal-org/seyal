// Letter-by-letter text change: random characters settle left to right. Sets the final text at once when motion is off.
import { readMotion } from '@/lib/prefs';

const POOL = 'abcdefghijklmnopqrstuvwxyz0123456789=./_-';

export function scramble(el: HTMLElement, text: string, ms = 320): () => void {
  if (readMotion() === 'off') {
    el.textContent = text;
    return () => undefined;
  }
  const t0 = performance.now();
  let raf = 0;
  const step = (now: number) => {
    const p = Math.min(1, (now - t0) / ms);
    const settled = Math.floor(p * text.length);
    let out = text.slice(0, settled);
    for (let i = settled; i < text.length; i++) out += text[i] === ' ' ? ' ' : (POOL[Math.floor(Math.random() * POOL.length)] ?? '');
    el.textContent = out;
    if (p < 1) raf = requestAnimationFrame(step);
  };
  raf = requestAnimationFrame(step);
  return () => cancelAnimationFrame(raf);
}
