// Highlights the "On this page" entry for the heading nearest the top of the viewport. Loaded on demand
// by TocSpy; the page works without it. Marks `aria-current="location"` on the active link.
export function startScrollspy(toc: HTMLElement): () => void {
  const links = new Map<string, HTMLAnchorElement>();
  for (const a of toc.querySelectorAll<HTMLAnchorElement>('a[href^="#"]')) links.set(decodeURIComponent(a.hash.slice(1)), a);
  const headings = [...links.keys()].map((id) => document.getElementById(id)).filter((e): e is HTMLElement => e !== null);
  if (headings.length === 0) return () => {};
  let current: string | undefined;
  const mark = (id: string | undefined) => {
    if (id === current) return;
    if (current) links.get(current)?.removeAttribute('aria-current');
    if (id) links.get(id)?.setAttribute('aria-current', 'location');
    current = id;
  };
  const visible = new Set<string>();
  const observer = new IntersectionObserver(
    (entries) => {
      for (const e of entries) {
        if (e.isIntersecting) visible.add(e.target.id);
        else visible.delete(e.target.id);
      }
      // The first heading in document order that is inside the top band; else keep the last one passed.
      const first = headings.find((h) => visible.has(h.id));
      if (first) mark(first.id);
      else {
        const above = headings.filter((h) => h.getBoundingClientRect().top < 0).at(-1);
        mark(above?.id);
      }
    },
    { rootMargin: '-80px 0px -65% 0px' },
  );
  for (const h of headings) observer.observe(h);
  return () => {
    observer.disconnect();
    mark(undefined);
  };
}
