// Lazy chunk: scroll-driven depth for the screenshots. It only writes a CSS custom property (`--py`, px) on
// elements with `data-depth`; the CSS turns it into a transform, so layout never changes. Work happens in
// response to scroll events while the section is near the viewport, in at most one frame per event burst, and
// never when the page is idle.
import { parallaxOffset } from './parallax-math';

export function startParallax(root: HTMLElement): () => void {
  const layers = [...root.querySelectorAll<HTMLElement>('[data-depth]')];
  let frame = 0;
  let near = false;

  const update = () => {
    frame = 0;
    const vh = window.innerHeight;
    for (const layer of layers) {
      const slot = layer.parentElement;
      if (!slot) continue;
      const r = slot.getBoundingClientRect();
      layer.style.setProperty('--py', `${parallaxOffset(r.top + r.height / 2, vh, Number(layer.dataset.depth))}px`);
    }
  };
  const onScroll = () => {
    if (!frame) frame = requestAnimationFrame(update);
  };

  const io = new IntersectionObserver(
    (entries) => {
      const now = entries.some((e) => e.isIntersecting);
      if (now === near) return;
      near = now;
      if (near) {
        window.addEventListener('scroll', onScroll, { passive: true });
        window.addEventListener('resize', onScroll, { passive: true });
        onScroll();
      } else {
        window.removeEventListener('scroll', onScroll);
        window.removeEventListener('resize', onScroll);
      }
    },
    { rootMargin: '200px 0px' },
  );
  io.observe(root);

  return () => {
    io.disconnect();
    window.removeEventListener('scroll', onScroll);
    window.removeEventListener('resize', onScroll);
    if (frame) cancelAnimationFrame(frame);
    for (const layer of layers) layer.style.removeProperty('--py');
  };
}
