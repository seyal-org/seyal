import { PAGES } from '@site/nav.ts';

export type PaletteResult = {
  readonly id: string;
  readonly title: string;
  /** Group label shown beside the title. */
  readonly kind: string;
  readonly href: string;
};

/**
 * A palette search source. Pages are one source; the docs slice adds a Pagefind source with the same
 * shape (async, loaded on first query). `search('')` returns the entries shown before typing.
 */
export type PaletteSource = {
  readonly id: string;
  readonly search: (query: string) => PaletteResult[] | Promise<PaletteResult[]>;
};

export const pagesSource: PaletteSource = {
  id: 'pages',
  search(query) {
    const q = query.trim().toLowerCase();
    return PAGES.filter((p) =>
      q === '' ? p.featured : `${p.title} ${p.keywords.join(' ')}`.toLowerCase().includes(q),
    ).map((p) => ({ id: `page:${p.href}`, title: p.title, kind: 'Page', href: p.href }));
  },
};

type PagefindSub = { readonly title: string; readonly url: string };
type PagefindData = { readonly url: string; readonly meta: { readonly title?: string }; readonly sub_results?: readonly PagefindSub[] };
type Pagefind = { readonly search: (q: string) => Promise<{ readonly results: readonly { readonly data: () => Promise<PagefindData> }[] }> };

const BASE = process.env.NEXT_PUBLIC_BASE_PATH ?? '';
let pagefind: Promise<Pagefind | null> | undefined;

/** Loads the static search engine on first use. A missing index (dev server) yields no results, once. */
function loadPagefind(): Promise<Pagefind | null> {
  pagefind ??= import(/* webpackIgnore: true */ /* turbopackIgnore: true */ `${BASE}/pagefind/pagefind.js`).then(
    (m: Pagefind) => m,
    () => null,
  );
  return pagefind;
}

const MAX_PAGES = 6;
const MAX_HEADINGS = 3;
/** Pagefind urls are site paths; the router adds the base path itself. */
const route = (url: string) => (BASE && url.startsWith(`${BASE}/`) ? url.slice(BASE.length) : url);

/**
 * Docs full-text search with Pagefind: pages and the headings inside them. The index and script load when the
 * first query is typed, and the query is matched in the browser; nothing is sent anywhere.
 */
export const docsSource: PaletteSource = {
  id: 'docs',
  async search(query) {
    const q = query.trim();
    if (q.length < 2) return [];
    const pf = await loadPagefind();
    if (!pf) return [];
    const { results } = await pf.search(q);
    const pages = await Promise.all(results.slice(0, MAX_PAGES).map((r) => r.data()));
    return pages.flatMap((d) => {
      const title = d.meta.title ?? d.url;
      const headings = (d.sub_results ?? []).filter((s) => s.url.includes('#') && s.title !== title).slice(0, MAX_HEADINGS);
      return [
        { id: `doc:${d.url}`, title, kind: 'Docs', href: route(d.url) },
        ...headings.map((s) => ({ id: `doc:${s.url}`, title: s.title, kind: `Docs · ${title}`, href: route(s.url) })),
      ];
    });
  },
};

export const DEFAULT_SOURCES: readonly PaletteSource[] = [pagesSource, docsSource];
