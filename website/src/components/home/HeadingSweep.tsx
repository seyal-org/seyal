'use client';

import { useEffect } from 'react';
import { readMotion } from '@/lib/prefs';

const POOL = 'abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789=/_-<>';
const DURATION = 850;

/**
 * The diagonal sweep: when a section's heading first scrolls into view its letters start as random characters
 * and settle along a diagonal (left to right, line by line), so arriving at a new section is felt before it is read.
 * Each letter keeps its measured width, so nothing around the heading moves. The heading is named with aria-label
 * while it plays and restored to plain text afterwards. Motion off, reduced motion or no IntersectionObserver: the
 * heading is never touched.
 */
function play(el: HTMLElement): void {
  const text = el.textContent ?? '';
  if (!text.trim()) return;
  el.setAttribute('aria-label', text);
  const spans: HTMLSpanElement[] = [];
  const frag = document.createDocumentFragment();
  for (const word of text.split(/(\s+)/)) {
    if (/^\s+$/.test(word)) {
      frag.append(document.createTextNode(' '));
      continue;
    }
    const w = document.createElement('span');
    w.style.whiteSpace = 'nowrap';
    w.setAttribute('aria-hidden', 'true');
    for (const ch of word) {
      const s = document.createElement('span');
      s.textContent = ch;
      s.dataset.ch = ch;
      s.style.display = 'inline-block';
      w.append(s);
      spans.push(s);
    }
    frag.append(w);
  }
  el.replaceChildren(frag);
  const box = el.getBoundingClientRect();
  const lineH = parseFloat(getComputedStyle(el).lineHeight) || box.height;
  const cells = spans.map((s) => {
    const r = s.getBoundingClientRect();
    s.style.width = `${r.width}px`;
    s.style.textAlign = 'center';
    // A random letter wider than the real one is cut at the sides (never above or below), so the line cannot grow.
    s.style.clipPath = 'inset(-0.4em 0 -0.4em 0)';
    const row = Math.round((r.top - box.top) / lineH);
    return { s, at: ((r.left - box.left) / Math.max(1, box.width)) * 0.6 + row * 0.22 };
  });
  const span = Math.max(...cells.map((c) => c.at), 0.01) + 0.18;
  const t0 = performance.now();
  const step = (now: number) => {
    const p = Math.min(1, (now - t0) / DURATION) * span;
    let done = true;
    for (const c of cells) {
      const ch = c.s.dataset.ch ?? '';
      if (p >= c.at + 0.12) {
        c.s.textContent = ch;
        c.s.style.color = '';
      } else if (p >= c.at) {
        c.s.textContent = POOL[Math.floor(Math.random() * POOL.length)] ?? ch;
        c.s.style.color = 'var(--accent-text)';
        done = false;
      } else {
        c.s.textContent = ch.trim() ? (POOL[Math.floor(Math.random() * POOL.length)] ?? ch) : ch;
        c.s.style.color = 'var(--text-tertiary)';
        done = false;
      }
    }
    if (!done || p < span) requestAnimationFrame(step);
    else {
      el.textContent = text;
      el.removeAttribute('aria-label');
    }
  };
  requestAnimationFrame(step);
}

export function HeadingSweep() {
  useEffect(() => {
    if (readMotion() === 'off' || typeof IntersectionObserver === 'undefined') return;
    if (matchMedia('(prefers-reduced-motion: reduce)').matches) return;
    // Headings already on screen when the page opens stay still: the sweep marks arriving at a section by scrolling.
    let scrolled = scrollY > 0;
    const arm = () => {
      scrolled = true;
      removeEventListener('scroll', arm);
    };
    if (!scrolled) addEventListener('scroll', arm, { passive: true });
    const io = new IntersectionObserver(
      (entries) => {
        for (const e of entries) {
          if (!e.isIntersecting) continue;
          io.unobserve(e.target);
          if (scrolled && readMotion() !== 'off') play(e.target as HTMLElement);
        }
      },
      { threshold: 0.7 },
    );
    const heads = document.querySelectorAll<HTMLElement>('main section[id] h2');
    heads.forEach((h) => io.observe(h));
    return () => {
      io.disconnect();
      removeEventListener('scroll', arm);
    };
  }, []);
  return null;
}
