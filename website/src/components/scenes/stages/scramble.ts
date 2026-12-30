// Letter-by-letter text change: random characters settle left to right. Sets the final text at once when motion is off.
import { readMotion } from '@/lib/prefs';

const POOL = 'abcdefghijklmnopqrstuvwxyz0123456789=./_-';

export function scramble(el: HTMLElement, text: string, ms = 320): () => void {
  if (readMotion() === 'off') {
    el.textContent = text;
    return () => undefined;
  }
  // The callers animate inside an aria-live region, so each intermediate frame would otherwise be
  // announced as random gibberish. Hide the element from assistive technology while it scrambles and
  // reveal it only once, with the settled text, so a screen reader hears one stable string, not noise.
  const priorHidden = el.getAttribute('aria-hidden');
  const priorText = el.textContent;
  const reveal = () => {
    if (priorHidden === null) el.removeAttribute('aria-hidden');
    else el.setAttribute('aria-hidden', priorHidden);
  };
  el.setAttribute('aria-hidden', 'true');
  const t0 = performance.now();
  let raf: number | undefined;
  const step = (now: number) => {
    const p = Math.min(1, (now - t0) / ms);
    if (p < 1) {
      const settled = Math.floor(p * text.length);
      let out = text.slice(0, settled);
      for (let i = settled; i < text.length; i++) out += text[i] === ' ' ? ' ' : (POOL[Math.floor(Math.random() * POOL.length)] ?? '');
      el.textContent = out;
      raf = requestAnimationFrame(step);
    } else {
      raf = undefined;
      // Reveal before writing the final text so the live region announces the settled string once.
      reveal();
      el.textContent = text;
    }
  };
  raf = requestAnimationFrame(step);
  return () => {
    if (raf === undefined) return;
    cancelAnimationFrame(raf);
    raf = undefined;
    // The next demo state may supersede this one. Do not expose an intermediate frame.
    el.textContent = priorText;
    reveal();
  };
}
